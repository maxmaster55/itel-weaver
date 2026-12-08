#!/usr/bin/env python3
"""Find call sites of trace veneers in the user image (Thumb). Output: user_sites.tsv
(addr, which veneer, r0/r1 constants if recoverable by simple backward scan)."""
import struct,sys,re
from capstone import *
u=open('/mnt/data/proj/itel/dump/backup-20261106-093440/user.bin','rb').read(); base=0x88000000
V={0x880da460:"T_D",0x880d9f40:"T_F",0x880d9f38:"T_0",0x880d9910:"T_E",0x880da478:"PRINTF"}
md=Cs(CS_ARCH_ARM,CS_MODE_THUMB); md.detail=False
out=open(sys.argv[1] if len(sys.argv)>1 else 'user_sites.tsv','w'); out.write('addr\tkind\tr0\tr1\tr2\n')
ins=list(md.disasm(u,base))   # linear sweep (may desync in data; adequate for a census)
regs={}
import collections; cnt=collections.Counter()
hist=[]
def lit(i):
    m=re.match(r'(r\d+), \[pc, #(-?0x[0-9a-f]+|-?\d+)\]',i.op_str)
    if m:
        a=((i.address+4)&~3)+int(m.group(2),0); o=a-base
        if 0<=o<len(u)-4: return m.group(1),struct.unpack_from('<I',u,o)[0]
for i in ins:
    if i.mnemonic=='ldr':
        r=lit(i)
        if r: regs[r[0]]=r[1]
    elif i.mnemonic in('mov','movs') and re.match(r'r\d+, #',i.op_str):
        r,v=i.op_str.split(', #'); regs[r]=int(v,0)
    elif i.mnemonic in('bl','blx') and i.op_str.startswith('#'):
        t=int(i.op_str[1:],16)
        if t in V:
            cnt[V[t]]+=1
            out.write(f"{i.address:#x}\t{V[t]}\t{regs.get('r0','')}\t{regs.get('r1','')}\t{regs.get('r2','')}\n")
        regs={}
print(cnt)
