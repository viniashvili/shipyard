# Renders the 12x12 pixel ship logo (crates/shipyard-ui/src/components/logo.rs) onto a 1024px macOS-style icon.
# Usage: python3 scripts/app-icon.py /tmp/icon.png, then scale it into crates/shipyard-ui/packaging (PNG sizes via sips/rsvg, icon.icns via iconutil).
import zlib, struct, sys
N=1024; CELL=48
RUNS=[(5,0,1,'hull'),(6,0,1,'c'),(4,1,1,'a'),(5,1,1,'hull'),(6,1,1,'b'),(3,2,2,'a'),(5,2,1,'hull'),(6,2,2,'b'),
 (2,3,3,'a'),(5,3,1,'hull'),(6,3,3,'b'),(1,4,4,'a'),(5,4,1,'hull'),(6,4,4,'b'),(0,5,5,'a'),(5,5,1,'hull'),(6,5,5,'b'),
 (5,6,1,'hull'),(5,7,1,'hull'),(0,8,12,'hull'),(1,9,10,'hull'),(2,10,8,'hull')]
COL={'a':(0xd4,0xd4,0xd8),'b':(0x4f,0xd1,0xe8),'c':(0x45,0xd2,0x7c),'hull':(0xec,0xec,0xed)}
img=[[(0,0,0,0)]*N for _ in range(N)]
# Background: Apple icon grid (824px square, ~185px corner radius), dark with a subtle top-down gradient.
M=(N-824)//2; R=185
for y in range(M,N-M):
    t=(y-M)/824; c=(int(0x2a-(0x2a-0x16)*t),int(0x2a-(0x2a-0x16)*t),int(0x30-(0x30-0x1a)*t))
    for x in range(M,N-M):
        dx=max(M+R-x,0,x-(N-M-1-R)); dy=max(M+R-y,0,y-(N-M-1-R))
        d=(dx*dx+dy*dy)**0.5-R
        if d<=0: img[y][x]=c+(255,)
        elif d<1: img[y][x]=c+(int(255*(1-d)),)
ox=(N-12*CELL)//2; oy=(N-11*CELL)//2
for x,y,w,k in RUNS:
    for yy in range(oy+y*CELL,oy+(y+1)*CELL):
        for xx in range(ox+x*CELL,ox+(x+w)*CELL): img[yy][xx]=COL[k]+(255,)
raw=b''.join(b'\0'+bytes(v for p in row for v in p) for row in img)
def chunk(t,d): return struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d)&0xffffffff)
open(sys.argv[1],'wb').write(b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',N,N,8,6,0,0,0))+chunk(b'IDAT',zlib.compress(raw,9))+chunk(b'IEND',b''))
