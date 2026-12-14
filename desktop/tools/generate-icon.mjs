// Regenerate the exact native icon assets without additional dependencies.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
function raster(n){
  const out=new Uint8Array(n*n*4);
  const sd=(x,y,cx,cy,w,h,r)=>{const a=Math.abs(x-cx)-w+r,b=Math.abs(y-cy)-h+r;return Math.hypot(Math.max(a,0),Math.max(b,0))+Math.min(Math.max(a,b),0)-r;};
  for(let y=0;y<n;y++)for(let x=0;x<n;x++){
    let rgba=[0,0,0,0];
    for(let sy=0;sy<4;sy++)for(let sx=0;sx<4;sx++){
      const u=(x+(sx+.5)/4)*128/n,v=(y+(sy+.5)/4)*128/n;
      let c=[0,0,0,0];
      if(sd(u,v,64,64,61,61,26)<=0){
        c=[24,31,42,255];
        if(Math.abs(sd(u,v,78,50,27,27,9))<=4.2)c=[110,176,255,255];
        const front=sd(u,v,50,78,27,27,9);
        if(front<=4.2)c=front>=-4.2?[241,246,252,255]:[24,31,42,255];
      }
      for(let k=0;k<4;k++)rgba[k]+=c[k];
    }
    const p=(y*n+x)*4;
    for(let k=0;k<4;k++)out[p+k]=Math.round(rgba[k]/16);
    if(out[p+3])for(let k=0;k<3;k++)out[p+k]=Math.min(255,Math.round(rgba[k]*255/rgba[3]));
  }
  return out;
}
const bytes=(...arr)=>Uint8Array.from(arr);
function concat(...arrays){const result=new Uint8Array(arrays.reduce((sum,a)=>sum+a.length,0));let p=0;for(const a of arrays){result.set(a,p);p+=a.length}return result;}
const be=n=>bytes(n>>>24,n>>>16,n>>>8,n),le=n=>bytes(n,n>>>8,n>>>16,n>>>24);
const ascii=s=>Uint8Array.from([...s].map(c=>c.charCodeAt(0)));
function crc(data){let c=0xffffffff;for(const b of data){c^=b;for(let i=0;i<8;i++)c=(c>>>1)^((c&1)?0xedb88320:0);}return (c^0xffffffff)>>>0;}
function chunk(name,data){const payload=concat(ascii(name),data);return concat(be(data.length),payload,be(crc(payload)));}
function png(n){
  const rgba=raster(n),raw=new Uint8Array(n*(1+n*4));for(let y=0;y<n;y++)raw.set(rgba.subarray(y*n*4,(y+1)*n*4),y*(1+n*4)+1);
  const blocks=[bytes(0x78,0x01)];let a=1,b=0;for(const v of raw){a=(a+v)%65521;b=(b+a)%65521}
  for(let i=0;i<raw.length;i+=65535){const part=raw.subarray(i,i+65535),l=part.length;blocks.push(bytes(i+l===raw.length?1:0,l,l>>>8,~l,~l>>>8),part);}
  blocks.push(be((b<<16)|a));
  return concat(bytes(137,80,78,71,13,10,26,10),chunk("IHDR",concat(be(n),be(n),bytes(8,6,0,0,0))),chunk("IDAT",concat(...blocks)),chunk("IEND",bytes()));
}
function ico(sizes){const images=sizes.map(png);let offset=6+16*sizes.length;const entries=sizes.map((s,i)=>{const p=images[i];const entry=concat(bytes(s===256?0:s,s===256?0:s,0,0,1,0,32,0),le(p.length),le(offset));offset+=p.length;return entry;});return concat(bytes(0,0,1,0,sizes.length,0),...entries,...images);}
for(const [name,data] of [["icon.png",png(128)],["icon.ico",ico([16,32,48,64,128])]]){
  writeFileSync(fileURLToPath(new URL("../src-tauri/icons/"+name,import.meta.url)),data);
}
