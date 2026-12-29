
(function(){
"use strict";
var $=function(s){return document.querySelector(s)},
$$=function(s,r){return[].slice.call((r||document).querySelectorAll(s))};
var I={db:'<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',
cal:'<rect x="3" y="5" width="18" height="16" rx="3"/><path d="M8 3v4M16 3v4M3 11h18"/>',
copy:'<rect x="9" y="9" width="11" height="11" rx="3"/><path d="M5 15V6a2 2 0 0 1 2-2h9"/>',
globe:'<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18"/>',
app:'<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="3" width="7" height="7" rx="2"/><rect x="3" y="14" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/>',
qr:'<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><path d="M14 14h3v3h-3z"/>',
home:'<path d="M3 11 12 4l9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/>',
link:'<path d="M10 14a4 4 0 0 0 5.6 0l3-3a4 4 0 0 0-5.6-5.6l-1 1M14 10a4 4 0 0 0-5.6 0l-3 3a4 4 0 0 0 5.6 5.6l1-1"/>',
layers:'<path d="m12 3 9 5-9 5-9-5zM3 13l9 5 9-5"/>',
info:'<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>',
user:'<circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 3.6-6 8-6s8 2 8 6"/>',
key:'<circle cx="8" cy="14" r="4"/><path d="M10.8 11.2 20 2M16.8 4.4l2.8 2.8M13.8 7.4l2.8 2.8"/>'};
function ic(n,s){return '<svg width="'+(s||20)+'" height="'+(s||20)+'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">'+(I[n]||"")+'</svg>'}
$$('[data-i]').forEach(function(e){e.innerHTML=ic(e.dataset.i)});
// theme: follows the system until the visitor picks light or dark
var root=document.documentElement,LS="sub-theme",th=$("#th");
try{var saved=localStorage.getItem(LS);if(saved==="dark"||saved==="light")root.setAttribute("data-theme",saved)}catch(e){}
if(th)th.onclick=function(){var sys=matchMedia("(prefers-color-scheme:dark)").matches;
var dark=root.getAttribute("data-theme")==="dark"||(!root.getAttribute("data-theme")&&sys);
var to=dark?"light":"dark";root.setAttribute("data-theme",to);try{localStorage.setItem(LS,to)}catch(e){}};
$$(".card").forEach(function(card){card.addEventListener("pointermove",function(e){
var r=card.getBoundingClientRect();card.style.setProperty("--mx",(e.clientX-r.left)+"px");
card.style.setProperty("--my",(e.clientY-r.top)+"px")})});
// toast + copy + confetti + ripple
var ts=$("#ts"),tt;
function toast(m,x,y){if(ts){ts.textContent=m;ts.classList.add("on");clearTimeout(tt);
tt=setTimeout(function(){ts.classList.remove("on")},2000)}if(x!=null)burst(x,y)}
function cp(s,msg,e){function ok(){toast(msg,e&&e.clientX,e&&e.clientY)}
function fb(){var a=document.createElement("textarea");a.value=s;document.body.appendChild(a);a.select();
try{document.execCommand("copy")}catch(x){}a.remove();ok()}
if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(s).then(ok,fb);else fb()}
function rip(b,e){var r=b.getBoundingClientRect(),s=document.createElement("span"),
z=Math.max(r.width,r.height)/4;s.className="r";
s.style.cssText="width:"+z+"px;height:"+z+"px;left:"+(e.clientX-r.left-z/2)+"px;top:"+(e.clientY-r.top-z/2)+"px";
b.appendChild(s);setTimeout(function(){s.remove()},650)}
$$(".btn").forEach(function(b){b.addEventListener("click",function(e){if(e.isTrusted)rip(b,e)})});
var sh=$("#sh");
function sheet(t,p,i){var h=$("#sht"),pp=$("#shp"),img=$("#qr2");
if(h)h.textContent=t;if(pp)pp.textContent=p;
if(img)img.src=new URL("qr.png?i="+encodeURIComponent(i),location.href).href;
if(sh){sh.classList.add("on");sh.setAttribute("aria-hidden","false")}}
function sheetOff(){if(!sh)return;sh.classList.remove("on");sh.setAttribute("aria-hidden","true");
var img=$("#qr2");if(img)img.removeAttribute("src")}
if(sh){var shx=$("#shx");if(shx)shx.onclick=sheetOff;
sh.addEventListener("click",function(e){if(e.target===sh)sheetOff()});
document.addEventListener("keydown",function(e){if(e.key==="Escape")sheetOff()})}
var lst=$("#lst"),items=lst?$$("#lst [data-q]"):[],sq=$("#sq");
if(sq&&lst)sq.oninput=function(){var q=this.value.toLowerCase();
items.forEach(function(r){r.classList.toggle("hide",r.dataset.q.indexOf(q)<0)})};
if(lst)lst.addEventListener("click",function(e){var b=e.target.closest("button");if(!b)return;
if(b.dataset.all){cp(b.dataset.all,b.dataset.m,e);return}
if(b.dataset.u){cp(b.dataset.u,b.dataset.m,e);return}
if(b.dataset.qr!=null&&b.dataset.qr!=="")sheet(b.dataset.t,b.dataset.p,b.dataset.qr)});
var fm=$("#fmt");
if(fm)fm.addEventListener("click",function(e){var b=e.target.closest("button");if(b&&b.dataset.u)cp(b.dataset.u,b.dataset.m,e)});
var lnk=$("#lnk"),cpb=$("#cp"),dl=$("#dl"),qr=$("#qr");
if(cpb&&lnk)cpb.onclick=function(e){cp(lnk.textContent.trim(),cpb.dataset.m,e)};
if(dl&&qr)dl.onclick=function(){var a=document.createElement("a");a.href=qr.src;
a.download="subscription-qr.png";document.body.appendChild(a);a.click();a.remove()};
// numbers count up once; the ring follows with the same easing
var rp=$("#rp"),ringRun=false;
function count(){if(ringRun)return;ringRun=true;var els=$$("[data-n]"),go=+rp.dataset.p||0;
if(matchMedia("(prefers-reduced-motion:reduce)").matches){
els.forEach(function(n){n.textContent=n.dataset.n});
if(rp)rp.style.strokeDashoffset=314-314*go/100;return}
var t0=performance.now();
(function f(t){var k=Math.min((t-t0)/1400,1),z=1-Math.pow(1-k,3);
els.forEach(function(n){n.textContent=Math.round(+n.dataset.n*z)});
if(rp)rp.style.strokeDashoffset=314-314*go/100*z;
if(k<1)requestAnimationFrame(f)})(t0)}
// page router: #home / #configs / #share / #apps
var T={};
$$(".nav a").forEach(function(a){var k=(a.getAttribute("href")||"#home").slice(1);T[k]=a.textContent.trim()});
function show(){var p=(location.hash||"#home").slice(1);if(!T[p])p="home";
$$(".page").forEach(function(s){s.classList.toggle("on",s.id===p)});
$$(".nav a").forEach(function(a){a.classList.toggle("on",a.getAttribute("href")==="#"+p)});
var ttl=$("#ttl");if(ttl&&ttl.firstChild&&T[p])ttl.firstChild.nodeValue=T[p];
scrollTo(0,0);count()}
addEventListener("hashchange",show);show();
// wave under the hero
var wv=$("#wv"),w=wv?wv.getContext("2d"):null,ph=0,dpr=Math.min(devicePixelRatio||1,2),
red=matchMedia("(prefers-reduced-motion:reduce)").matches;
function wr(){if(!wv)return;var r=wv.getBoundingClientRect();
if(r.width){wv.width=r.width*dpr;wv.height=r.height*dpr}}
if(wv){wr();addEventListener("resize",wr);
(function wave(){var W=wv.width,H=wv.height;
if(!W||!H||wv.offsetParent===null){wr();requestAnimationFrame(wave);return}
w.clearRect(0,0,W,H);
[[.5,'#8d74ff',1],[.35,'#33d4ff',1.6],[.25,'#ff8a3d',2.3]].forEach(function(ln,i){
w.beginPath();for(var x=0;x<=W;x+=4){var y=H*.55+Math.sin(x/(70*dpr)*ln[2]+ph*ln[2]+i)*H*.3*ln[0]
+Math.sin(x/(30*dpr)+ph*2)*H*.05;x?w.lineTo(x,y):w.moveTo(x,y)}
w.strokeStyle=ln[1];w.lineWidth=2.2*dpr;w.shadowColor=ln[1];w.shadowBlur=10*dpr;w.stroke()});
if(!red)ph+=.025;requestAnimationFrame(wave)})()}
// confetti
var cvr=$("#fx"),c=cvr?cvr.getContext("2d"):null,B=[];
function rsz(){if(cvr){cvr.width=innerWidth;cvr.height=innerHeight}}rsz();addEventListener("resize",rsz);
function burst(x,y){if(!c)return;for(var i=0;i<28;i++){var a=Math.random()*6.28,s=Math.random()*5+2;
B.push({x:x,y:y,vx:Math.cos(a)*s,vy:Math.sin(a)*s-3,l:1,h:['#33d4ff','#8d74ff','#ff8a3d'][i%3]})}}
(function lp(){if(c){c.clearRect(0,0,cvr.width,cvr.height);
B=B.filter(function(b){b.x+=b.vx;b.y+=b.vy;b.vy+=.16;b.l-=.02;c.globalAlpha=Math.max(b.l,0);
c.fillStyle=b.h;c.beginPath();c.arc(b.x,b.y,3,0,6.28);c.fill();return b.l>0})}
requestAnimationFrame(lp)})()
})();
