import sys,struct
# xref.py file textoff textvm textsize targetvm : find adrp+add/ldr pairs that build targetvm
f=open(sys.argv[1],'rb'); off=int(sys.argv[2],16); vm=int(sys.argv[3],16); n=int(sys.argv[4],16); tgt=int(sys.argv[5],16)
f.seek(off); b=f.read(n)
for i in range(0,len(b)-8,4):
    w=struct.unpack_from('<I',b,i)[0]
    if w & 0x9f000000 != 0x90000000: continue
    imm=((w>>29)&3)|(((w>>5)&0x7ffff)<<2)
    if imm & (1<<20): imm-=1<<21
    pc=vm+i; page=(pc & ~0xfff)+(imm<<12)
    if page != tgt & ~0xfff: continue
    rd=w&31
    for j in range(1,6):
        if i+4*j>=len(b): break
        x=struct.unpack_from('<I',b,i+4*j)[0]
        if x & 0xffc00000 == 0x91000000 and (x>>5)&31==rd and page+((x>>10)&0xfff)==tgt: print(hex(pc)); break
