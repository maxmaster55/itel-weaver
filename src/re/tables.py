exec(open('imports.py').read().split('def score')[0])
uw=[struct.unpack_from('<I',U,i)[0] for i in range(0,len(U)-4,4)]
runs=collections.Counter(); ex={}
i=0
while i<len(uw):
    j=i
    while j<len(uw) and uw[j]&1 and (uw[j]>>24)==(uw[i]>>24) and uw[j]>0x1000000: j+=1
    if j-i>=6:
        runs[uw[i]>>24]+=j-i; ex.setdefault(uw[i]>>24,(hex(i*4),[hex(x) for x in uw[i:i+4]]))
    i=max(j,i+1)
for k,n in runs.most_common(6): print(hex(k<<24),n,ex[k])
