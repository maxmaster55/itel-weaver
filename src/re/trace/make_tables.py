#!/usr/bin/env python3
"""From trace_sites.tsv (+user_sites.tsv) build:
 modules.tsv  id_mod, class, name, purity, nsites   (runtime table: ~50 lines)
 ids.tsv      id, id_mod, class, func, source, desc, kind  (human table)
 ids.bin      sorted array of {u32 id; u32 func} little endian (optional runtime table)
 funcs.tsv    func addr -> source module (all functions that contain trace sites)"""
import csv,collections,struct,re
rows=[r for r in csv.DictReader(open('trace_sites.tsv'),delimiter='\t')]
def short(n): return re.sub(r'^PS__','',n).split('__')[-1] if n.startswith('PS__') else n
mods=collections.defaultdict(collections.Counter)
ids={}
for r in rows:
    if r['kind'] in ('T_F','T_0','T_W','T_D') and r['id_hex']:
        i=int(r['id_hex'],16); m=i>>20
        mods[m][short(r['source_module'])]+=1
        ids.setdefault(i,[]).append(r)
for l in open('user_sites.tsv').read().splitlines()[1:]:
    p=l.split('\t')
    if p[1]=='T_D' and p[3]:
        i=int(p[3]); mods[i>>20]['USER_IMAGE']+=1
with open('modules.tsv','w') as o:
    o.write('id_mod\tclass_for_F0W\tname\tpurity\tnsites\talso\n')
    for m in sorted(mods):
        c=mods[m]; tot=sum(c.values()); n,k=c.most_common(1)[0]
        cl=(m-12)//4 if m>=12 and (m-12)%4==0 or m>=12 else ''
        o.write(f"{m}\t{cl}\t{n}\t{k/tot:.2f}\t{tot}\t{','.join(x for x,_ in c.most_common(4)[1:])}\n")
with open('ids.tsv','w') as o, open('ids.bin','wb') as b:
    o.write('id\tid_hex\tid_mod\tfunc\tsource\tdesc_or_fmt\tkinds\tnsites\n')
    for i in sorted(ids):
        rs=ids[i]; r=rs[0]
        o.write(f"{i}\t{i:#x}\t{i>>20}\t{r['caller_func']}\t{r['source_module']}\t{r['desc']}\t{','.join(sorted({x['kind'] for x in rs}))}\t{len(rs)}\n")
        b.write(struct.pack('<II',i,int(r['caller_func'],16)))
funcs=sorted({(int(r['caller_func'],16),r['source_module']) for r in rows if r['caller_func']})
with open('funcs.tsv','w') as o:
    for a,n in funcs: o.write(f"{a:#x}\t{n}\n")
print(len(ids),'ids',len(mods),'modules',len(funcs),'funcs')
