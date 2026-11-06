exec(open('imports.py').read().split('def score')[0])
pro=set(i for i in range(0,len(U)-2,2) if U[i+1]==0xb5 or U[i:i+2]==b'\x2d\xe9')
uw=[struct.unpack_from('<I',U,i)[0] for i in range(0,len(U)-4,4)]
for B in (0x88000000,0x88000200,0x87fffe00):
    p=[w for w in uw if w&1 and B<=w<B+len(U)]
    print(hex(B),'ptrs',len(p),'on prologue',sum((w-1-B) in pro for w in p))
