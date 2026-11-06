import struct,sys,collections
U=open('/mnt/data/proj/itel/dump/backup-20261106-093440/user.bin','rb').read()[0x200:]
K=open('/mnt/data/proj/itel/dump/hello-20261106-092734/kernel.bin','rb').read()[0x200:]
KB=0x20000000
usz=struct.unpack('<I',open('/mnt/data/proj/itel/dump/backup-20261106-093440/user.bin','rb').read()[0x30:0x34])[0]
U=U[:usz]
# collect Thumb BL/BLX (32-bit) as (offset, rel)
calls=[]
for i in range(0,len(U)-4,2):
    h1,h2=struct.unpack_from('<HH',U,i)
    if (h1&0xF800)==0xF000 and (h2&0xD000) in (0xD000,0xC000):
        S=(h1>>10)&1; imm10=h1&0x3FF; J1=(h2>>13)&1; J2=(h2>>11)&1; imm11=h2&0x7FF
        I1=1-(J1^S); I2=1-(J2^S)
        off=(S<<24)|(I1<<23)|(I2<<22)|(imm10<<12)|(imm11<<1)
        if S: off-=1<<25
        blx=(h2&0x1000)==0
        calls.append((i,off,blx))
out=[(i,o,b) for i,o,b in calls if not (0<=i+4+o<len(U))]
print('BL total',len(calls),'outside image',len(out))
def kfunc(a):
    o=a-KB
    if o<0 or o+4>len(K): return False
    w=K[o:o+4]
    # thumb push {..lr} = b5xx / e92d 4xxx ; arm push e92d
    return w[1]==0xb5 or w[0:2]==b'\x2d\xe9' or w[2:4]==b'\x2d\xe9'
best=[]
for base in range(0x20000000,0x22000000,0x1000):
    hits=sum(1 for i,o,b in out[:4000] if kfunc((base+i+4+o)&(~3 if b else ~1)))
    best.append((hits,base))
best.sort(reverse=True); print([(h,hex(b)) for h,b in best[:5]])
