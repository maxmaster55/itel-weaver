import struct,collections
U=open('/mnt/data/proj/itel/dump/backup-20261106-093440/user.bin','rb').read()
usz=struct.unpack_from('<I',U,0x30)[0]; U=U[0x200:0x200+usz]
K=open('/mnt/data/proj/itel/dump/hello-20261106-092734/kernel.bin','rb').read()
ksz=struct.unpack_from('<I',K,0x30)[0]; K=K[0x200:0x200+ksz]
# veneer entries anywhere in user image
ven=[]
for i in range(0,len(U)-8,4):
    if U[i:i+4]==b'\x04\xf0\x1f\xe5':
        ven.append((i,struct.unpack_from('<I',U,i+4)[0]))
print('veneers',len(ven),'offsets',hex(ven[0][0]),'..',hex(ven[-1][0]))
tg=[t for _,t in ven]
print('target range',hex(min(tg)),hex(max(tg)))
def score(B):
    h=0
    for t in tg:
        o=(t&~1)-B
        if 0<=o<len(K)-4:
            w=K[o:o+4]
            if t&1: h+= w[1]==0xb5 or w[:2]==b'\x2d\xe9'
            else: h+= w[2:4]==b'\x2d\xe9'
    return h
c=[(score(B),hex(B)) for B in range(0x80000000,0x81600000,0x1000)]
c.sort(reverse=True); print(c[:4])
