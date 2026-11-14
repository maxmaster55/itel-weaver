#!/usr/bin/env python3
"""Runtime tables for mocord: trace_files.txt (one source path per line, index = line no, 0-based),
trace_ids.bin (sorted records {u32 id; u16 file; u16 flags}, flags bit0..3 = kinds seen F,0,W,D),
trace_mods.txt ("MOD CLASS name" per id module)."""
import csv,struct,collections
path={}
for l in open('/mnt/data/agent-scratch/fulldec/index.tsv'):
    p=l.rstrip('\n').split('\t'); path[p[0]]=p[1]
files=[];fi={}
recs={}
KB={'T_F':1,'T_0':2,'T_W':4,'T_D':8}
for r in csv.DictReader(open('trace_sites.tsv'),delimiter='\t'):
    if r['kind'] in KB and r['id_hex']:
        n=path.get(r['source_module'],r['source_module'])
        if n not in fi: fi[n]=len(files); files.append(n)
        i=int(r['id_hex'],16)
        f,fl=recs.get(i,(fi[n],0)); recs[i]=(f,fl|KB[r['kind']])
open('trace_files.txt','w').write('\n'.join(files)+'\n')
with open('trace_ids.bin','wb') as b:
    for i in sorted(recs): b.write(struct.pack('<IHH',i,*recs[i]))
with open('trace_mods.txt','w') as o:
    for r in list(csv.DictReader(open('modules.tsv'),delimiter='\t')):
        o.write(f"{r['id_mod']} {r['class_for_F0W'] or '-'} {r['name']}\n")
print(len(files),'files',len(recs),'ids')
