#!/usr/bin/env python3
"""Upload a file to the phone over the Linux serial shell (/dev/ttyACM0), verified per chunk.

  scripts/phone-serial-upload.py SRC DST [CHUNK]

Only sends USB packets of length 0 or 1 mod 4: until ums9117-musb tail_mode is
proven, the phone reads the last byte of 2/3-mod-4 packets wrong (docs/gsm-dsp.md)."""
import os,sys,time,tty,hashlib
fd=os.open('/dev/ttyACM0',os.O_RDWR|os.O_NOCTTY|os.O_NONBLOCK); tty.setraw(fd)
Q=b'\x1b[6n'; REPLY=b'\x1b[24;01R'          # 8 bytes
def raw(c):
    while c:
        try: n=os.write(fd,c); c=c[n:]
        except BlockingIOError: time.sleep(0.001)
def pkt(c):
    """send c so that every USB packet has a safe length"""
    r=len(c)%4
    if r in (0,1): raw(c); return
    raw(c[:len(c)-r]); time.sleep(0.01)
    for b in c[len(c)-r:]: raw(bytes([b])); time.sleep(0.01)
def rd(t=0.0):
    o=b''; e=time.time()+t
    while True:
        try:
            d=os.read(fd,65536); o+=d
            if Q in d: time.sleep(0.02); raw(REPLY)
        except BlockingIOError:
            if time.time()>=e: break
            time.sleep(0.02)
    return o
def line(c):
    c=c.encode()
    while (len(c)+1)%4 not in (0,1): c+=b' '
    pkt(c+b'\r')
def prompt(t=8):
    out=b''; e=time.time()+t
    while time.time()<e:
        out+=rd(0.3)
        if out.rstrip().endswith(Q): time.sleep(0.3); return out+rd(0)
    return out
def cmd(c,t=8): line(c); return prompt(t).decode(errors='replace')
if __name__=='__main__':
    src,dst=sys.argv[1],sys.argv[2]; C=int(sys.argv[3]) if len(sys.argv)>3 else 65536
    data=open(src,'rb').read()
    raw(b'\x03'); prompt()
    print(cmd('echo ready').strip()[-40:])
    cmd(f'rm -f {dst}')
    t=time.time(); i=0; retries=0
    while i<len(data):
        ch=data[i:i+C]; want=hashlib.md5(ch).hexdigest()
        line(f'stty raw -echo; head -c {len(ch)} > /tmp/c; stty sane; md5sum /tmp/c'); rd(0.7)
        for k in range(0,len(ch),4096): pkt(ch[k:k+4096]); time.sleep(0.003)
        out=prompt(20).decode(errors='replace')
        if want in out:
            cmd(f'cat /tmp/c >> {dst}'); i+=len(ch)
            print(f'{i}/{len(data)} {time.time()-t:.0f}s retries {retries}',flush=True)
        else:
            retries+=1; print('retry at',i,repr(out[-120:]),flush=True)
            raw(b'\x03'); time.sleep(0.5); line('stty sane'); prompt()
            if retries>10: sys.exit('too many retries')
    print('done %.0fs, local md5 %s'%(time.time()-t,hashlib.md5(data).hexdigest()))
    print(cmd(f'md5sum {dst}; ls -l {dst}'))
