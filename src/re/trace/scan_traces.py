#!/usr/bin/env python3
"""Scan the decompiled kernel for call sites of the six trace functions.
Writes trace_sites.tsv: func, class/level, id_dec, id_hex, id_module(id>>20), id_low20, caller_func, source_module, desc/format, nargs_shown
Usage: scan_traces.py [outdir]"""
import re, sys, bisect, collections, os
FD='/mnt/data/agent-scratch/fulldec/'
out=sys.argv[1] if len(sys.argv)>1 else os.path.dirname(os.path.abspath(__file__))
code=open('/mnt/data/agent-scratch/mocord/code.bin','rb').read()
def cstr(a):
    o=a-0x80E65000
    if not (0<=o<len(code)): return None
    e=code.find(b'\0',o,o+200)
    if e<0: return None
    s=code[o:e]
    if not all(32<=c<127 or c in (1,9,10) for c in s): return None
    return s.decode('latin1')
idx=[]
for l in open(FD+'index.tsv'):
    p=l.rstrip('\n').split('\t'); idx.append((int(p[4],16),p[0]))
idx.sort(); starts=[x[0] for x in idx]
def modname(a):
    i=bisect.bisect_right(starts,a)-1
    return idx[i][1] if i>=0 else '?'
FUNCS={0x81523192:'T_D',0x81519B5C:'T_F',0x81519AE4:'T_0',0x81519C9E:'T_W',0x812C87F4:'T_E',0x816FEBE0:'T_R'}
pat=re.compile(r'sub_(81523192|81519B5C|81519AE4|81519C9E|812C87F4|816FEBE0)\((.*)\)\s*;')
hdr=re.compile(r'^// ===== sub_([0-9A-Fa-f]+) @')
def split(args):
    r=[];d=0;cur='';q=False
    for ch in args:
        if ch=='"': q=not q
        if not q:
            if ch in '([': d+=1
            if ch in ')]': d-=1
            if ch==',' and d==0: r.append(cur.strip());cur='';continue
        cur+=ch
    if cur.strip(): r.append(cur.strip())
    return r
def num(s):
    try: return int(s,0)&0xffffffff
    except: return None
rows=[]
for part in range(4):
    cur=0
    for l in open(FD+f'part{part}.c',errors='replace'):
        m=hdr.match(l)
        if m: cur=int(m.group(1),16); continue
        for m in pat.finditer(l):
            f=int(m.group(1),16); a=split(m.group(2))
            def A(i): return a[i] if i<len(a) else ''
            if f==0x816FEBE0: cls='';idr=A(0);desc='';rest=a[1:]
            elif f==0x812C87F4: cls='';idr=A(0);desc='';rest=a[1:]   # (a,b) pair, no id
            elif f==0x81519AE4: cls=A(0);idr=A(1);desc='';rest=[]
            elif f==0x81519C9E: cls=A(0);idr=A(1);desc='n='+A(2);rest=a[3:]
            else:
                cls=A(0);idr=A(1);d=A(2);rest=a[3:]
                n=re.search(r'(?:loc|dword|unk|byte|word|a)_([0-9A-Fa-f]{8})',d)
                if d.startswith('"'): desc=d.strip('"')
                elif n and cstr(int(n.group(1),16)) is not None: desc=cstr(int(n.group(1),16))
                else: desc='?'+d
            idn=num(idr)
            rows.append((TF:=FUNCS[f],f,cls,idr,idn,cur,modname(cur),desc.replace('\t',' ').replace('\x01','\\x01'),len(rest),part))
with open(out+'/trace_sites.tsv','w') as o:
    o.write('kind\tfunc\tclass\tid\tid_hex\tid_mod\tid_low\tcaller_func\tsource_module\tdesc\tnargs_shown\n')
    for k,f,cls,idr,idn,cur,mn,desc,na,part in rows:
        o.write(f"{k}\t{f:#x}\t{cls}\t{idr}\t{'' if idn is None else hex(idn)}\t{'' if idn is None else idn>>20}\t{'' if idn is None else idn&0xfffff}\t{cur:#x}\t{mn}\t{desc}\t{na}\n")
# id -> module table (source file majority) for T_D,T_F,T_0,T_W (ids)
tab=collections.defaultdict(collections.Counter)
for k,f,cls,idr,idn,cur,mn,desc,na,part in rows:
    if idn is not None and k in('T_D','T_F','T_0','T_W'): tab[idn>>20][mn]+=1
with open(out+'/idmod_to_source.tsv','w') as o:
    o.write('id_module\tsource_module(count)...\n')
    for k in sorted(tab): o.write(f"{k}\t"+'\t'.join(f"{n}({c})" for n,c in tab[k].most_common(4))+'\n')
c=collections.Counter(r[0] for r in rows); print(c, len(rows))
