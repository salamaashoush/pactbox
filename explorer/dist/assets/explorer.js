(function(){let e=document.createElement(`link`).relList;if(e&&e.supports&&e.supports(`modulepreload`))return;for(let e of document.querySelectorAll(`link[rel="modulepreload"]`))n(e);new MutationObserver(e=>{for(let t of e)if(t.type===`childList`)for(let e of t.addedNodes)e.tagName===`LINK`&&e.rel===`modulepreload`&&n(e)}).observe(document,{childList:!0,subtree:!0});function t(e){let t={};return e.integrity&&(t.integrity=e.integrity),e.referrerPolicy&&(t.referrerPolicy=e.referrerPolicy),t.credentials=e.crossOrigin===`use-credentials`?`include`:e.crossOrigin===`anonymous`?`omit`:`same-origin`,t}function n(e){if(e.ep)return;e.ep=!0;let n=t(e);fetch(e.href,n)}})();var e=class extends Error{constructor(e){let t=Error,n=t.stackTraceLimit;n&&(t.stackTraceLimit=0),super(),n&&(t.stackTraceLimit=n),this.source=e}},t=class extends Error{constructor(e,t){try{var n=String(t instanceof Error?t.message:t)}catch{}super(n,{cause:t}),this.source=e}};function n(e){return e instanceof t?e.cause:e}var r=class extends Error{constructor(){super(``)}},i=class extends Error{constructor(){super(``)}},a=1024,o=2048,s=4096,c=8192,l=16384,u=1<<17,d=1<<18,f=1<<19,p=1<<22,m=1<<23,h=1<<20,g=1024,_=1<<21,v=1<<22,y={},b={},x=Symbol(`refresh`),S=Set;function C(e){let t=e.pe;for(;t;)t.R|=32,C(t),t=t.Ge}var w;function T(e){try{e()}catch(e){w||=[e],it()}}function E(e){let t=w;if(w=void 0,t&&!e)throw t[0]}function D(e,t=!1,n){let r=e.R;if(r&64)return;t&&(n||e.T===null||e.T.me===null&&e.T.Le===null||D(e,!1,!0),e.R=r|64,e.X&&(Jt(e),(e.m&1&&e.T?.Re!=null||r&2048||pt.length)&&it()));let i=n?e.T.me:e.pe;for(n?e.T.me=null:e.pe=null;i;)i.l&=-33,At(i,N),zt(i),i.Me=i,D(i,!0),i=i.Ge;if(n||(e.be=0),t&&!n&&!(r&32)&&e._parent!==null&&!(e._parent.R&64)){let t=e.Me,n=e.Ge;t===null?e._parent.pe=n:t.Ge=n,n!==null&&(n.Me=t),e.Me=null}if(ee(e,n),t&&e.ze){let t=e.ze;e.ze=void 0,T(t)}}function O(e,t){let n=e.pe;t.Me=null,t.Ge=n,n!==null&&(n.Me=t),e.pe=t}function ee(e,t){let n=t?e.T.Le:e.ke;if(n){if(t?e.T.Le=null:e.ke=null,Array.isArray(n))for(let e=n.length-1;e>=0;e--)T(n[e]);else T(n)}}function k(e,t){for(;e.l&4&&e._parent;)e=e._parent;if(e.id!=null)return ne(e.id,t?e.be++:e.be);throw Error()}function te(e){return k(e,!0)}function A(e,t,n){return e?.id??(t?n?.id:n?.id==null?void 0:te(n))}function ne(e,t){let n=t.toString(36),r=n.length-1;return e+(r?String.fromCharCode(64+r):``)+n}function re(){return mn?F:null}function j(){return F}function ie(e,t=F){return t&&(t.ke?Array.isArray(t.ke)?t.ke.push(e):t.ke=[t.ke,e]:t.ke=e),e}function ae(e){return!!(e.R&64)}function oe(e=!0){D(this,e),w&&!P.Y&&E()}function M(e){let t=F,n=e?.transparent??!1,r={id:A(e,n,t),l:n?4:0,R:0,Qe:!0,Ke:t?.Qe?t.Ke:t,pe:null,Ge:null,Me:null,ke:null,A:t?.A||b,be:0,T:null,_parent:t,dispose:oe};return t&&O(t,r),r}var se=null,ce=null,le=null,ue=null,de=null,fe=null,pe=null,me=null,he=null,ge=null,_e=null,ve=null,ye=null,be=null,xe=null,Se=null,Ce=null,we=null,Te=null,Ee=null,De=void 0,Oe=[];function ke(e,t=null){let n={ln:[],rn:[[],[]],fn:[],eo:null,_parent:t,P:e,Pe:null,tt:0,nt:!1,nn:null,Ue:!1,un:!1,I:null};return e||Oe.push(n),n}var Ae=null,je=null,Me=null;function Ne(e,t){if(P.Y&&!t||je!==null)return Le(e);Me===null?Me=Ie(e):Re(Ie(e),Me),it()}function Pe(e){return e.T.Re=Ie(e.T.Re)}function Fe(e){return e=Ie(e),Oe.indexOf(e)===-1?null:e}function Ie(e){for(;e.eo!==null;)e=e.eo;return e}function Le(e){let t=je;t===null?je=e===null?ke(!1):Ie(e):e!==null&&Re(Ie(e),t),P.Y||it()}function Re(e,t){e=Ie(e),t=Ie(t),e===t||e.P||t.P||(e.eo=t,t.tt+=e.tt,t.nt||=e.nt,ft(t.ln,e.ln),ft(t.rn[0],e.rn[0]),ft(t.rn[1],e.rn[1]),ft(t.fn,e.fn),e.I!==null&&ft(t.I??=[],e.I),Oe.splice(Oe.indexOf(e),1))}function ze(e){return e.tt!==0||Ve(e.ln,e)||!!de?.(e)}var Be=null;function Ve(e,t,n){for(let r=0;r<e.length;r++){let i=e[r];if(!(!(i.m&1)||i.R&64||i.l&8192||i.T.Re!==null&&Pe(i)!==t||n&&!n(i,t))){if(i.i===1){if(He(i,Be??t))return!0}else for(let e=i.o;e!==null;e=e.t){let n=e.u;if((n.i===1&&n.m&1||n.R&2048||n.l&16384&&n.m===1)&&(e.Ne===n.de||n.T?.U!=null)&&!(n.R&64)&&He(n,Be??t))return!0}}}return!1}function He(e,t){return!ge?.(e)&&!(e.R&32&&Ue(e,t))}function Ue(e,t){for(;e?.R&32;)e=e._parent;return e?.l&256&&e.T?.Re!=null&&Pe(e)===Ie(t)}var We=[];function Ge(e){We.push(e)}var Ke=[];function qe(e){At(e,N),e.R&=-4,Ke.push(e)}function Je(e,t){e.l|=256,Ye(e,t)}function Ye(e,t){let n=yn(e);n.Re!==t&&(n.Re=t,t.ln.push(e))}function Xe(e,t){for(let n=e.pe;n!==null;n=n.Ge)n.T?.Re?.P||(n.X!==void 0&&(n.l&256||Je(n,t),n.l|=h),Xe(n,t))}var N={et:Array(2e3).fill(void 0),p:!1,Fe:0,Et:0},Ze=0,Qe=!1,$e=!1,et=!1,tt=0,nt=0,rt=0;function it(){$e?st():Qe||(Qe=!0,!tt&&!P.Y&&queueMicrotask(wt))}var at=`[REACTIVITY_HALTED]`;function ot(e){if($e)return;$e=!0,E(!0);let t=at,n=e!==void 0&&globalThis.reportError;n||e===void 0?console.error(t):console.error(t,e),n&&n(e)}function st(){et||(et=!0,console.error(at))}var ct=class e{rn=[[],[]];Y=!1;flush(){if(!this.Y){this.Y=!0,Wn(),Ae=null,Me=null;try{Wt(),Nt(N,e._e),this.settle(),Ze++,Qe=N.Et>=N.Fe||pt.length!==0,this.run(1),this.run(2)}finally{this.Y=!1,Me=null}}}settle(){le?.()&&Nt(N,e._e);let t=je;je=null,ce?.(t);let n=t!==null&&!t.P?Ie(t):null;if(n!==null){let e=pt.length;for(let t=0;t<e;t++){let e=pt[t];if(!(e.l&2304)&&(e.T===null||e.T.Re===null||!e.T.Re.P)){if(e.ue===y&&e.m&4&&e.i!==1)continue;if(e.ue!==y&&!(e.m&5)&&e.T?.me==null&&e.T?.Le==null&&!e.T?.Te&&Qn(e,e.le,e.ue)){e.ue=y,e.l&=-129;continue}Je(e,n)}e.l&128&&Xe(e,n)}pt.length=0,ye?.(n),Ke.splice(0)}else{Ct();for(let e=0;e<We.length;e++){let t=We[e];t.T?.U==null&&!t.Ae&&Rt(t)}}We.length&&=0;let r=this.rn;this.rn=[[],[]];for(let e=Oe.length-1;e>=0;e--){let t=Oe[e];ze(t)||(Oe.splice(e,1),ue?.(t),ut(t),e=Oe.length)}be?.();let i=n&&Fe(n);xe?.(i);let a=i!==null;for(let e=0;e<2;e++)a&&ft(i.rn[e],r[e]),this.rn[e]=a||this.rn[e].length?[].concat(a?[]:r[e],this.rn[e]):r[e];if(Ke.length!==0){let e=Ke.splice(0).sort((e,t)=>e.he-t.he);for(let t=0;t<e.length;t++)e[t].R&64||gn(e[t])}_e?.()}run(e){let t=this.rn[e-1];t.length&&(this.rn[e-1]=[],Tt(t,e))}enqueue(e,t,n=Ae){e&&(n?.P?n:this).rn[e-1].push(t),it()}notify(e,t,n,r){return me?.(e,n&t,r)?!0:t&1?(n&1&&Ae===null&&Le(null),!0):!1}};function lt(e){let t;for(let n=0;n<e.fn.length;n++){let r=e.fn[n],i=r.T?.U?.source;if(!(r.R&64||r.m&2&&(r.i||!(r.l&8388608))&&i!==r&&(i?.m??2)&2)&&r.R&2048){t=1,e.P||(r.R&=~o),r.Ae=!1;for(let e=r.pe;e!==null;e=e.Ge)e.i&&(e.Ae=!1);fe?.(r),Et(r)}}return e.fn.length=0,t}function ut(e){let t=lt(e);for(let t=0;t<e.ln.length;t++){let n=e.ln[t];n.T.Re!==null&&Pe(n)===e&&(n.T.Re=null,St(n))}je===e&&(je=null),t?P.rn[1].push(()=>dt(e)):dt(e)}function dt(e){for(let t=0;t<2;t++)ft(P.rn[t],e.rn[t]),e.rn[t]=[]}function ft(e,t){for(let n=0;n<t.length;n++)e.push(t[n])}var pt=[];function mt(e,t){t.fn.push(e),e.R|=o}function ht(e){pt.push(e),P.Y||zn()}var gt=0;function _t(){gt++}function vt(e){e.we=gt;let t=!!(e.l&512)&&e.T?.De!==void 0;for(let n=e.o;n!==null;n=n.t){let r=n.u;r.R&4&&n.Ne===r.de&&(n!==r._||!e.X)&&(r.R|=s),t&&r.l&8?r.R|=256:(Et(r),r.R&8388608&&Mt(r._parent,1))}}function yt(e){e.Ae=!0,P.enqueue(e.i,e.W??=ct.q.bind(null,e))}function bt(e){return e.ue!==y&&(e.le=e.ue,e.ue=y)}function xt(e){return!(e.m&4)&&!!e.T?.Ee&&!e.T.Ve&&(e.ue=y,!0)}function St(e){if(!e.X){e.l&=-385,bt(e);return}let t=!!(e.m&1)&&(e.ue===y||xt(e)),n=e.l&_;if(!t&&e.T&&(e.T.Te=null),e.l=t?e.l&-1048833|g:e.l&-3147137,n){let t=e.ue;e.ue=y,e.ie=Ze+1,fn(e,2,t)}else bt(e)&&(e.m&=-5,e.T!=null&&(e.T.Ve=!1,e.T.je=y),e.i&&e.i!==3&&yt(e));e.Ie=!1,e.R&=~a,e.T?.U??Rt(e),e.m&1||(e.m&=-5),t||e.T==null||e.T.me===null&&e.T.Le===null||ct.Ce(e,!1,!0)}function Ct(){for(let e=0;e<pt.length;e++){let t=pt[e];t.l&2304||St(t)}pt.length=0}var P=new ct;function wt(e){if(nt>0)return e?e():void 0;if(e){tt++;try{return e()}finally{try{wt()}finally{tt--}}}if(!P.Y&&!$e){for(;Qe;)P.flush();E()}}function Tt(e,t){for(let n=0;n<e.length;n++)e[n](t)}function Et(e){N.Fe>e.he&&(N.Fe=e.he),Ot(e,N)}function Dt(e,t){let n=(e._parent?.Qe?e._parent.Ke?.he:e._parent?.he)??-1;n>=e.he&&(e.he=n+1);let r=e.he,i=t.et[r];if(i===void 0)t.et[r]=e;else{let t=i.We;t.ve=e,e.We=t,i.We=e}r>t.Et&&(t.Et=r)}function Ot(e,t){let n=e.R;n&12||(n&1?e.R=n&-4|10:(e.R=n|8,t.p&&Mt(e)),n&16||Dt(e,t))}function kt(e,t){let n=e.R;n&28||(e.R=n|16,Dt(e,t))}function At(e,t){let n=e.R;if(!(n&24))return;e.R=n&-25;let r=e.he;if(e.We===e)t.et[r]=void 0;else{let n=e.ve,i=t.et[r],a=n??i;e===i?t.et[r]=n:e.We.ve=n,a.We=e.We}e.We=e,e.ve=void 0}function jt(e){if(!e.p){e.p=!0;for(let t=0;t<=e.Et;t++)for(let n=e.et[t];n!==void 0;n=n.ve)n.R&8&&Mt(n)}}function Mt(e,t=2){let n=e.R;if(!((n&3)>=t)){e.R=n&-4|t;for(let t=e.o;t!==null;t=t.t)Mt(t.u,1)}}function Nt(e,t){for(e.p=!1,e.Fe=0;e.Fe<=e.Et;e.Fe++){let n=e.et[e.Fe];for(;n!==void 0;)n.R&8?t(n):Pt(n,e),n=e.et[e.Fe]}e.Et=0}function Pt(e,t){At(e,t);let n=e.he;for(let t=e.C;t;t=t.G){let e=t.S;e.X&&e.he>=n&&(n=e.he+1)}if(e.he!==n){e.he=n,Ft(e,n);for(let n=e.o;n!==null;n=n.t)n.u!==e._parent&&kt(n.u,t)}}function Ft(e,t){for(let n=e.pe;n;n=n.Ge)if(n.Qe)Ft(n,t);else if(n.he<=t){let e=n.R&24;At(n,N),n.he=t+1,e&&(e&8?Ot:kt)(n,N),Ft(n,t+1)}}var It;function Lt(e){let t=e.S,n=e.G,r=e.t,i=e.en;return r===null?t.Ze=i:r.en=i,i===null?(t.o=r,r===null&&(t.l&4096?It(t):t.T?.Ye&&T(t.T.Ye),t.X&&t.l&32&&!(t.R&32)&&!(t.m&1)&&(Bt?Bt.push(t):Ht(t)))):i.t=r,n}function Rt(e){let t=e._,n=t===null?e.C:t.G;if(n!==null){do n=Lt(n);while(n!==null);t===null?e.C=null:t.G=null}}function zt(e){e.C&&(e._=null,Rt(e))}var Bt=null,Vt=e=>Bt=e;function Ht(e){At(e,N),zt(e),D(e,!0)}var Ut=new S;function Wt(){if(Ut.size!==0){for(let e of Ut)!e.o&&e.l&32&&!(e.m&1)&&!(e.R&96)&&Ht(e);Ut.clear()}}function Gt(e,t){let n=t._;if(n!==null&&n.S===e)return;let r=null,i=t.R&4;if(i&&(r=n===null?t.C:n.G,r!==null&&r.S===e))return r.Ne=t.de,t._=r;let a=e.Ze;if(a!==null&&a.u===t&&(!i||a.Ne===t.de))return;let o=t._=e.Ze={S:e,u:t,G:r,en:a,t:null,Ne:t.de};n===null?t.C=o:n.G=o,a===null?e.o=o:a.t=o,_t()}function Kt(e,t){return!e.T?.se?.has(t)&&((yn(e).se??=new S).add(t),!0)}function qt(e,t){let n=e.T?.se;return n?.delete(t)?(n.size||(e.T.se=void 0),!0):!1}function Jt(e){e.T!==null&&(e.T.Ee=null)}function Yt(e){e.T!==null&&(e.T.se=void 0)}function Xt(e,t){for(let n=e.C;n;n=n.G){let e=n.S;if(!(e.R&64)&&(e===t?e.m&1:e.T?.se?.has(t)))return!0}return!1}function Zt(e,t){yn(e).fe=!0,t.source&&Kt(e,t.source),e.m&2||Qt(e,t.source,t)}function Qt(t,n,r){if(!n){t.T!==null&&(t.T.U=null);return}let i=r instanceof e&&r.source===n?r:t.T?.U;yn(t).U=i instanceof e&&i.source===n?i:new e(n)}function $t(e,t){for(let n=e.o;n!==null;n=n.t)t(n.u,n)}function en(e,t){let n=new S,r=e=>{let i=n.has(e);t(e,i)!==!1&&!i&&(n.add(e),$t(e,r))};$t(e,r)}function tn(e){e.X&&e.l&32&&!e.o&&!(e.R&32)&&!(e.m&1)&&(e.R&8?e.R|=p:Ht(e))}function nn(e){let t;if(en(e,(e,n)=>{!n&&!e.o&&e.l&32&&(t??=[]).push(e)}),t)for(let e of t)tn(e)}function rn(e,n,r){return!(e.l&256||r&&e.R&16384&&P.Y&&!e.rr)||Ae?!1:(Yt(e),e.T&&(e.T.fe=!1),(e.m&=6)&2||Qt(e),e.ue=n instanceof t?n:new t(e,n),e.l|=128|_,on(e),it(),!0)}function an(e,t){let n=!1;en(e,(e,r)=>{!r&&e.T?.U===t&&(Et(e),n=!0)}),n&&it()}function on(e,t=e){qt(e,t);let n=!1,r;if(en(e,(i,a)=>{if(a||t!==e&&Xt(i,t)||!qt(i,t))return!1;i.ie=Ze;let o=i.T?.se?.values().next().value,s=i.m&2;o?s||Qt(i,o):(i.m&=-2,s||Qt(i),i.l&256&&!(t.m&1)&&Le(Pe(i)),i.T?.fe&&(Et(i),n=!0),i.T!==null&&(i.T.fe=!1),!i.o&&i.l&32&&(r??=[]).push(i),we?.(i,e))}),r)for(let e of r)tn(e);n&&it()}function sn(e){return typeof e==`object`&&!!e&&typeof e.then==`function`}function cn(e){let t=e.T?.Se;t!=null&&(e.T.Se=null,t())}function ln(t,n,r,i){let a=!1,o=!1;if(typeof n==`object`&&n&&Pn(()=>{a=n[Symbol.asyncIterator],o=!a&&sn(n)}),!o&&!a)return t.T!==null&&(t.T.Ee=null),t.Ie=!1,n;yn(t).Ee=n,t.T.ce=rt||0x7fffffff,t.T.se=void 0;let s,c=r=>{if(t.T?.Ee!==n)return;let a=r instanceof e;a&&t.Ie?(Jt(t),Zt(t,r),t.ie=Ze):((a||!rn(t,r))&&(fn(t,a?1:2,r),a||D(t,!1,!0)),a&&on(t),t.ie=Ze,a||nn(t),i?.(r,a))},l=(e,i)=>{if(t.T?.Ee!==n||t.R&2)return;let a=Ce&&pt.some(e=>e.ue!==y),o=t.m&4;if(dn(t),r){if(!r(e,o,c))return}else $n(t,()=>e);t.ue===y&&(t.Ie=!1,Rt(t)),on(t),it(),(i||!a)&&wt(),i?.()},u=()=>t.l&32&&!t.o&&!(t.m&1)?(Ht(t),!0):!1,d=(e,r)=>{let i=e[Symbol.asyncIterator](),a=!1,o=!1,d=!r,f=()=>{if(!o){o=!0;try{let e=i.return?.();sn(e)&&e.then(void 0,()=>{})}catch{}}};ie(f,r),yn(t).Se=f;let p=()=>{try{u()||m()}catch(e){c(e)}},m=()=>{let e,r,f=!1,h=!1,g=!0,_=i.next();if((sn(_)?_:{then:e=>void e(_)}).then(r=>{if(g&&d)e=r,f=!0,r.done&&(o=!0);else if(t.T?.Ee!==n)return;else r.done?(o=!0,a?(it(),wt()):l(void 0),u()):(a=!0,l(r.value,p))},e=>{g&&d?(r=e,h=!0):t.T?.Ee===n&&(o=!0,c(e),u())}),g=!1,h){if(o=!0,c(r),d)throw r;return!0}return f&&!e.done?(s=e.value,a=!0,m()):f&&e.done},h=m();return d=!1,a||h},f=null,p=(e,t)=>{let n=!1;if(typeof e==`object`&&e&&Pn(()=>{n=e[Symbol.asyncIterator]}),!n)return!1;s=void 0;let r=d(e,t);return t||(f=r),!0};if(o){let e=!1,r=!1,i,a=!0;if(n.then(r=>{if(a)s=r,e=!0;else{try{if(t.T?.Ee===n&&!(t.R&64)&&p(r,t))return;l(r)}catch(e){c(e)}u()}},e=>{a?(i=e,r=!0):(c(e),u())}),a=!1,r)throw c(i),i;e?p(s)||(t.Ie=!1):f=!1}if(a&&p(n),f!==null){if(!f){if(t.Ie)return t.le;throw new e(F)}t.Ie=!1}return s}function un(e,t=!1){e.T?.se&&Yt(e),e.T?.fe&&(e.T.fe=!1),e.m=t?0:e.m&4,e.T?.U&&Qt(e);let n=On(e);n&&n.call(e)}function dn(e,t=!1){let n=e.T?.se;n&&(n.delete(e),n.size)?(e.T.fe=!1,t&&(e.m=1),Qt(e,n.values().next().value)):un(e,t)}function fn(n,r,i){r===2&&!(i instanceof t)&&!(i instanceof e)&&(i=new t(n,i));let a=r===1&&i instanceof e&&i.source;a?(n.m&2&&(n.T.Te=n.T.U),Kt(n,a)):Yt(n),n.m=r|(r===2?n.m&12?8:0:r===1&&n.m&8?4:n.m&4),a?Qt(n,a,i):yn(n).U=i;let o=On(n);o?o.call(n):pn(n,r,i)}function pn(t,n,r){let i=n===1&&r instanceof e&&r.source;$t(t,(e,a)=>{e.ie=Ze,e.l&16384||n===1&&a.Ne!==e.de?(n!==1&&qt(e,t)&&on(e,t),Et(e),it()):i&&e.T?.se?.has(i)?Ae===null&&(e.l&2304)==256&&P.Y&&!he?.(e,i.ie===Ze)&&Le(Pe(e)):(i||n!==1&&(e.T?.U!==r||e.T?.se))&&(ht(e),n!==1||(e.l&2304)!=256||e.i||Le(Pe(e)),fn(e,n,r),e.rr?.st(n,r))})}ct._e=e=>{e.i===3?(At(e,N),e.Ae=!0,P.enqueue(2,e.Z)):e.R&32&&!(e.R&65536)?qe(e):gn(e)},ct.Ce=D;var mn=!1,F=null,hn;function gn(t,n=!1){_t();let r=t.i,i,a=Ae,m=se&&(hn=n&&(a||hn)),h=t.l&_;if(!n){if(At(t,N),t.T!==null&&(t.T.Ee=null,cn(t)),t.l&256){let e=Pe(t);e.P||t.l&524288||(t.l&8421376?e!==je&&!(t.m&4||t.l&1048576)&&(t.ue!==y&&vt(t),t.ue=y,t.l&=-257):Ne(e,he?.(t,t.m&4)))}if(r===3||t.l&128){let e=Bt;Vt(i=[]),D(t),Vt(e)}else(t.pe!==null||t.ke!==null)&&wn(t);t.l&2097152&&(t.ue=y,t.l^=_)}let g=t.m&4,v=t.m&2&&t.T?.U,b=!!(t.m&1)&&t.T?.se,x=t.T?.se?.has(t),S=!1,C=!!(t.R&8192)&&!((t.m&1||t.ue!==y&&!(t.R&1024))&&t.T!==null&&!t.T.Ve),w=F;F=t,t._=null,t.de++;let T=t.R&p;t.R=4|t.R&(32|c),t.ie=Ze;let E=t.ue===y?t.le:t.ue,O=t.he,ee=!1,k=!1,te=mn;mn=!0;try{if(t.l&64)E=t.X(E),t.T!==null&&(t.T.Ee=null),t.Ie=!1;else{let e=t.T?.Ee,n=t.X(E),r=typeof n==`object`&&!!n,i=t.T?.Ee!==e;E=i||!r?n:ln(t,n),!i&&!r&&(t.T!==null&&(t.T.Ee=null),t.Ie=!1)}t.m===0&&t.T===null||un(t,n)}catch(n){let r=n instanceof e;if(r&&t.Ie)Zt(t,n);else if((r||!(S=rn(t,n,!0)))&&(r&&(yn(t).fe=!0),fn(t,r?1:2,n),r&&x&&!t.T?.Ee&&on(t)),(r||S)&&b)for(let e of b)e!==t&&!(t.T?.se?.has(e)&&(e.m&1||Xt(t,e)))&&on(t,e)}finally{if(mn=te,ee=(t.R&s)!==0,k=!!(t.R&(m?a||r||!(t.m&1)?128|l:0:128)),t.R=t.R&(96|o|l|u|d|f)|(n?t.R&256:0),F=w,i)for(let e of i)tn(e);t.T!==null&&(t.T.Ve=C&&!!(t.m&1))}if(t.R&64){zt(t),Jt(t);return}let A=!!t.T?.U||S;if(!A){let e=t.ue===y,i=e?t.le:t.ue,a=je??Me,o=e&&g&&!r||!!t.T?.Te||!!(v&&a)||!!h||!Qn(t,i,E);if(r&&o&&!(t.R&262144&&!t.Ae&&Object.is(t.ge,E))&&e&&(t.Ae=!t.T?.U,n||P.enqueue(r,t.W??=ct.q.bind(null,t),null)),!A){if(o)(n?!(a!==null&&(k||Cn(w)?.R&128)):r&&t.ue===y)?t.le=E:(t.ue=E,v&&(t.T.Te=v),n&&(Je(t,a),t.m|=4,he?.(t,!m&&je))),t.o!==null&&vt(t);else if(t.he!=O)for(let e=t.o;e!==null;e=e.t)kt(e.u,N)}if(!o&&!t.T?.U&&(v&&an(t,v),b))for(let e of b)e!==t&&on(t,e);x&&!(t.m&5)&&on(t)}if(n&&k&&t.m&1){let e=je??Me;e&&!e.P&&(r&&he?.(t)===2||Je(t,e))}t.T?.U||t.ue!==y||r&&t.Ae||(n||r===3?Rt(t):Ge(t)),(t.ue!==y||t.T!==null&&(t.T.me!==null||t.T.Le!==null)||t.m&5&&(!n||t.m&1))&&(t.l|=128,ht(t)),ee&&(Et(t),it()),T&&tn(t)}function _n(e){if(!(e.R&68)){if(e.R&1)for(let t=e.C;t;t=t.G){let n=t.S;if(n.X&&_n(n),e.R&2)break}(e.R&2||e.T?.U&&e.ie<Ze&&!e.T?.Ee)&&gn(e),e.R&=376|a|o|l|u|d|f}}function vn(e,t){let n=t?.transparent??!1,r=typeof t==`object`&&!!t&&`loadingValue`in t,i={id:A(t,n,F),l:(n?4:0)|!!t?.ownedWrite|(!F||t?.lazy?32:0)|(t?.sync?64:0)|(t?.ae?2:0)|(t?.xe??0),ye:t?.equals??Mn,ke:null,A:F?.A??b,be:0,X:e,le:r?t.loadingValue:void 0,he:0,ve:void 0,We:null,C:null,_:null,de:0,o:null,Ze:null,_parent:F,Ge:null,Me:null,pe:null,R:t?.lazy?512:0,m:r?0:4,ie:Ze,ue:y,we:-1,Ie:r,T:null};return t?.unobserved&&(yn(i).Ye=t.unobserved),An(i,t),i}function yn(e){return e.T??={Ee:null,Se:null,U:void 0,fe:void 0,se:void 0,Ye:void 0,De:void 0,me:null,Le:null,Re:null,Ve:!1,je:y,Be:-1,ce:0,Ue:!1,I:0,Te:null}}function bn(e,t){e.R|=128,(t.m&4||e.i!==1)&&Ne(Pe(t),!e.i&&e.m&4||he?.(e))}function xn(e,t){let n=Se&&e.l&32768,r=se&&Ae!==null;if(!(n&&Ee(e,t))&&!((!r||e.m&4&&t.m&1)&&!n&&(!(e.l&1<<23)||t.l&1024))){let i=Pe(t);if(r&&Ae.over&&Ie(Ae.over)===i&&!n)return!1;if(!(!r&&i===je&&!n||Sn(e,i)))return mt(e,i),(r||n)&&pe(e,t),!0}return bn(e,t),!1}function Sn(e,t){return(e.m&4||e.l&1048576)&&e.l&256&&Pe(e)===t}function Cn(e){return e!==null&&e.Qe?e.Ke:e}function wn(e){C(e);let t=yn(e);t.Le=e.ke,t.me=e.pe,e.ke=null,e.pe=null,e.be=0}function Tn(e,t,n,r,i){let a=i?.transparent??!1,o={id:A(i,a,F),l:r<<23|(a?4:0)|!!i?.ownedWrite|(i?.sync?64:0)|(i?.xe??0),ye:!1,ke:null,A:F?.A??b,be:0,X:e,le:void 0,he:0,ve:void 0,We:null,C:null,_:null,de:0,o:null,Ze:null,_parent:F,Ge:null,Me:null,pe:null,R:512,m:4,ie:Ze,ue:y,we:-1,Ie:!1,Ae:!1,ge:void 0,qe:t,Je:n,ze:void 0,i:r,T:null};return i?.unobserved&&(yn(o).Ye=i.unobserved),An(o,kn),o}var En=null;function Dn(e){En=e}function On(e){return e.i?En:null}var kn={lazy:!0};function An(e,t){e.We=e;let n=F?.Qe?F.Ke:F;F&&O(F,e),n&&(e.he=n.he+1),De?.(e),!t?.lazy&&gn(e,!0)}function jn(e,t){let n={ye:t?.equals??Mn,l:+!!t?.ownedWrite|(t?.ae?2:0),le:e,o:null,Ze:null,ie:Ze,ue:y,we:-1,T:null};return t?.unobserved&&(yn(n).Ye=t.unobserved),n}function Mn(e,t){return e===t}var Nn=null;function Pn(e,t){let n=mn;mn=!1;try{return e()}finally{mn=n}}var Fn=0;function In(e,t){if(e.R&512)e.R&=-513,gn(e,!0);else if(e.R&64&&e.l&32){let t=e._parent;if(t!==null){if(t.R&64){e.l&=-33;return}e.R&32||O(t,e)}gn(e,!0)}}function Ln(e,t){return!t||e.ue===y||t.l&16}var Rn=!1;function zn(){Rn=!0}function Bn(e){return P.Y||e.ue===y||e.l&4194304?y:e.l&256?e.T.Be===Ze?e.T.je:y:e.le}function Vn(e){let t=e.T;t.Be!==Ze&&(t.je=e.ue,t.Be=Ze,Rn=!0)}var Hn=[];function Un(e){return e.R|=s,!0}function Wn(){if(Rn=!1,Hn.length!==0){for(let e of Hn)e.l&=~v;Hn.length=0}}function Gn(e,t){e.he>=N.Fe||e.R&1?(Mt(t),jt(N),_n(e)):t.l&65536&&_n(e);let n=e.he;e._parent===t?e.R|=m:n>=t.he&&Ft(t,t.he=n+1)}function Kn(e){let t=F;if(t?.Qe&&(t=t.Ke),Nn!==null)return Nn(e,t);if(typeof e.X==`function`&&In(e),!e.X&&e.T?.De===void 0&&(!Rn||e.ue===y)&&!(e.l&2048))return t&&(mn&&Gt(e,t),e.l&256&&!(t.l&16)&&xn(t,e))||!t||e.ue===y||t.l&16||e.ue===e.le&&Object.is(e.ue,e.le)?e.le:(Yn(t),e.ue);let n=!1,r;if(t&&(mn&&(r=Gt(e,t),e.X&&Gn(e,t)),e.l&256&&!(e.l&2048)&&!(t.l&16)&&(e.m&4?bn(t,e):n=xn(t,e))),e.m&1&&!n){if(t){if(!(t.l&16)||e.m&4)throw!mn&&e!==t&&Gt(e,t),e.T?.U}else if(e.m&4)throw e.T?.U}if(e.X&&e.m&2){if(r&&e.ie<Ze&&!(e.R&32))return gn(e),Kn(e);throw!n&&e.l&2097152&&Jn(e,t),e.T?.U}(n||!t)&&qn(e);let i=Jn(e,n?null:t);return!t&&typeof e.X==`function`&&e.l&32&&!(e.m&1)&&!e.o&&(Ut.add(e),it()),i}function qn(e){if(e.T?.Te)throw e.T.Te}function Jn(t,n){if(t.ue!==y&&t.m&4&&(!n||n.l&16)){if(Fn>0){let e=Cn(F);if(e&&t.l&256&&Sn(e,Pe(t)))return t.ue}throw new e(null)}let r=n&&Rn?Bn(t):y;if(r!==y)return Un(n),r;if(Ln(t,n))return t.le;if(Yn(n,t),t.l&2097152)throw t.ue;return t.ue}function Yn(e,t){t?.m&4||(e.R|=l)}function Xn(e){P.Y||e.l&4194304||(e.l|=v,Hn.push(e))}var Zn=null;function Qn(t,n,r){if(t.ye===Mn)return n===r;try{return t.ye&&t.ye(n,r)}catch(n){if(!(n instanceof e))return fn(t,2,n),!0}}function $n(e,t){Zn!==null&&Zn(e);let n=e.ue===y?e.le:e.ue;if(typeof t==`function`&&(t=t(n)),e.l&256&&Le(Pe(e)),!(e.m&4||e.T?.Te||!Qn(e,n,t)))return t;let r=e.ue!==y;return r?e.l&256&&!P.Y&&Vn(e):ht(e),e.ue=t,F!==null&&Xn(e),e.X!==void 0&&(e.ie=Ze),r&&e.we===gt||(vt(e),it()),t}function er(e,t){let n=e.l&256&&!(e.R&1024)&&Pe(e)!==je;if(n&&typeof t==`function`){let n=t(e.le);t=()=>n}return e.m&2&&(e.T.Te=e.T.U,fn(e,0)),t=$n(e,t),e.l&=~_,n?(e.R=e.R&-2|2,Ot(e,N),it()):e.ue!==y&&(e.R|=a),t}function I(e,t){let n=F,r=mn;F=e,mn=!1;try{return t()}finally{F=n,mn=r}}var tr=null;function nr(e,t){return{id:Symbol(t),defaultValue:e}}function rr(e,t=j()){let n;if(t&&(n=t.A[e.id]),n===void 0&&(n=e.defaultValue),n===void 0)throw new i;return n}function ir(e,t,n=j()){if(!n)throw new r;n.A={...n.A,[e.id]:t===void 0?e.defaultValue:t}}function ar(e,t,n,r){let i=Tn(e,t,n,r?.user?2:1,r);gn(i,!0),r?.defer?bt(i):i.ue===y&&(i.T?.Re?.P||i.i===2||r?.schedule?P.enqueue(i.i,cr.bind(null,i),i.T?.Re):cr(i,0))}function or(){let e=this.m,t=this.T?.U;if(e&2){if(P.notify(this,1,0),this.i===2){this.m&2&&yt(this);return}sr(this,n(t))}else this.i===2?e&1&&this.Ae&&!t?.source?.T?.Ve&&(yn(this).fe=!(this.Ae=!1)):this.i===1&&P.notify(this,3,e,t)}function sr(e,t,n){if(!P.notify(e,2,2))throw ot(t),t}function cr(e,r){if(!e.Ae||e.R&64||r&&ve?.(e)||r&&Te?.(e))return;if(e.m&2&&e.i===2){let t=n(e.T?.U);e.ge=e.le,e.Ae=!1;try{e.Je?e.Je(t,()=>{let t=e.ze;e.ze=void 0,t?.()}):console.error(t)}catch(t){sr(e,t)}return}let i=e.T?.U==null,a=e.ze;e.ze=void 0;try{a?.(),e.ze=e.qe(e.le,e.ge)}catch(n){yn(e).U=new t(e,n),e.m|=2,sr(e,n)}finally{e.ge=e.le,e.Ae=!1,i&&Rt(e)}}ct.q=cr,Dn(or);var lr=Symbol(0),ur=Symbol(0),dr=null;function fr(e){return ie(e)}function pr(e){let t=Kn.bind(null,e);return t[x]=e,t}function L(e,t){if(typeof e==`function`){let n=vn(e,t);return n.l&=-33,[pr(n),er.bind(null,n)]}let n=jn(e,t);return tr!==null&&tr(n),[pr(n),$n.bind(null,n)]}function mr(e,t){return pr(vn(e,t))}function hr(e,t,n){ar(e,t.effect||t,t.error,{user:!0,...n})}function gr(e,t,n){ar(e,t,void 0,n)}function _r(e,t,n){let r=typeof n?.keyed==`function`?n.keyed:void 0,i=t.length>1,a=t,o={H:M(),it:0,st:e,ot:[],ft:a,ht:[],ln:[],Xe:r,ct:r||n?.keyed===!1?[]:void 0,lt:i&&n?.keyed!==!1?[]:void 0,ut:n?.keyed===!1,L:n?.fallback},s=vn(wr.bind(o),void 0);return s.l&=-33,pr(s)}var vr={ownedWrite:!0};function yr(e,t,n,r){let i=e.ot,a=e.it-1,o=[],s=[],c=[],l=256,u=r,d=r;for(;u<=a&&d<=n-1;){let e=i[u],r=t[d];if(e===r){let e=u;do d++;while(++u<=a&&d<n&&i[u]===t[d]);c.push(e,d-u+e,u-e);continue}let f=-1,p=Math.min(32-o.length,a-u,l);for(let e=1;e<=p;e++)if(i[u+e]===r){f=e;break}l-=f===-1?p:f;let m=-1;p=Math.min(32-s.length,n-1-d,l);for(let n=1;n<=p;n++)if(t[d+n]===e){m=n;break}if(l-=m===-1?p:m,f!==-1&&(m===-1||f<=m))for(;f-->0;)o.push(u++);else if(m!==-1)for(;m-->0;)s.push(d++);else{if(l<=0||o.length===32||s.length===32)return!1;o.push(u++),s.push(d++)}}for(;u<=a;u++){if(o.length===32)return!1;o.push(u)}for(;d<=n-1;d++){if(s.length===32)return!1;s.push(d)}return br(e,t,n,r,o,s,c)}function br(e,t,n,r,i,a,o){let s=e.ot,c,l,u;if(a.length!==0)for(u=Array(i.length),l=0;l<a.length;l++){let e=-1;for(c=0;c<i.length;c++)if(!u[c]&&s[i[c]]===t[a[l]]){e=c;break}if(e===-1)return!1;u[e]=!0,a[l]=a[l]<<6|e}for(c=0;c<i.length;c++){let e=s[i[c]];if(e===void 0)return!1;for(l=r-1;(l=s.indexOf(e,l+1))!==-1;)if(!i.includes(l))return!1}let d=e.ht,f=e.ln,p=d.slice(0,n),m=f.slice(0,n);for(let e=0;e<o.length;e+=3){let t=o[e],n=o[e+1];if(t!==n)for(let r=0;r<o[e+2];r++)p[n+r]=d[t+r],m[n+r]=f[t+r]}for(l=0;l<a.length;l++){let e=a[l]>>6,t=i[a[l]&63];p[e]=d[t],m[e]=f[t]}for(e.ht=p,e.ln=m,e.it=n,e.ot=t,c=0;c<i.length;c++)u!==void 0&&u[c]||f[i[c]].dispose();return!0}function xr(e,t,n,r,i,a,o,s,c){let l=e.Xe,u=e.ot,d=e.ln,f=[],p=n;for(let m=n;m<=i;p++,m++){let i=l?l(t[m]):t[m];for(;p<=r&&(l?l(u[p]):u[p])!==i;)f.push(d[p++]);if(p>r)return o.fill(void 0),null;a[m]=e.ht[p],o[m-n]=d[p],s&&(s[m-n]=e.ct[p]),c&&(c[m-n]=e.lt[p])}for(;p<=r;p++)f.push(d[p]);return f}function Sr(e,t,n,r,i,a,o,s,c){let l=e.ln,u=e.ct,d=e.lt,f=e.it,p=n-f,m,h;if(p>0)for(l.length=n,u&&(u.length=n),d&&(d.length=n),m=f-1,h=n-1;m>i;m--,h--)l[h]=l[m],u&&(u[h]=u[m]),d&&(d[h]=d[m]);else if(p<0){for(m=i+1,h=a+1;m<f;m++,h++)l[h]=l[m],u&&(u[h]=u[m]),d&&(d[h]=d[m]);l.length=n,u&&(u.length=n),d&&(d.length=n)}for(h=r;h<=a;h++)l[h]=o[h-r],u&&Cr(u[h]=s[h-r],t[h]),d&&$n(d[h]=c[h-r],h);for(h=a+1;h<n;h++)u&&Cr(u[h],t[h]),d&&p!==0&&$n(d[h],h)}var Cr=(e,t)=>e.le===t&&e.ue===y||$n(e,t);function wr(){this.H.Ke=j();let e=this.st()||[];e[lr],e=dr?.(e[ur])??e;let t=e.length;return I(this.H,Tr.bind(this,e,t)),this.ht}function Tr(e,t){let n=e.slice(0),r,i,a,o,s,c=this.ct?this.ut?()=>(o[a]=jn(n[i],vr),this.ft(pr(o[a]),i)):()=>(o[a]=jn(n[i],vr),s&&(s[a]=jn(i,vr)),this.ft(pr(o[a]),s?pr(s[a]):void 0)):this.lt?()=>{let e=n[i];return s[a]=jn(i,vr),this.ft(e,pr(s[a]))}:()=>{let e=n[i];return this.ft(e)};if(t===0)this.it!==0&&(this.H.dispose(!1),this.ln=[],this.ot=[],this.ht=[],this.it=0,this.ct&&=[],this.lt&&=[]),this.L&&!this.ht.length&&(this.ln[0]?.dispose(),this.ht[0]=I(this.ln[0]=M(),this.L));else if(this.it===0){let e=Array(t),l=Array(t);o=this.ct&&Array(t),s=this.lt&&Array(t);try{for(i=0;i<t;i++)a=i,e[i]=I(l[i]=M(),c)}catch(e){for(r=0;r<=i;r++)l[r]?.dispose();throw e}this.ln[0]&&this.ln[0].dispose(),this.ht=e,this.ln=l,o&&(this.ct=o),s&&(this.lt=s),this.ot=n,this.it=t}else{let e,l,u,d,f,p,m,h,g;for(e=0,l=Math.min(this.it,t);e<l&&(this.ot[e]===n[e]||this.ct&&kr(this.Xe,this.ot[e],n[e]));e++)this.ct&&Cr(this.ct[e],n[e]);for(l=this.it-1,u=t-1;l>=e&&u>=e&&(this.ot[l]===n[u]||this.ct&&kr(this.Xe,this.ot[l],n[u]));l--,u--);if(e===t&&this.it===t){this.ot=n;return}if(t<=this.it&&l-e>64&&this.ct===void 0&&this.lt===void 0){let r=e+(u-e>>1),i=n[r],a=Math.min(l,r+32),o=Math.max(e,r-32);for(;o<=a&&this.ot[o]!==i;)o++;if(o<=a&&yr(this,n,t,e))return}let _=t-this.it,v=u-e+1,y=Array(t),b=Array(v);o=this.ct?Array(v):void 0,s=this.lt?Array(v):void 0;let x=_<0?xr(this,n,e,l,u,y,b,o,s):null;if(x!==null)x.length!==0&&(h=x);else{for(p=new Map,m=Array(v),i=u;i>=e;i--)d=n[i],f=this.Xe?this.Xe(d):d,r=p.get(f),m[i-e]=r===void 0?-1:r,p.set(f,i);for(r=e;r<=l;r++)d=this.ot[r],f=this.Xe?this.Xe(d):d,i=p.get(f),i!==void 0&&i!==-1?(y[i]=this.ht[r],b[i-e]=this.ln[r],o&&(o[i-e]=this.ct[r]),s&&(s[i-e]=this.lt[r]),i=m[i-e],p.set(f,i)):(h??=[]).push(this.ln[r]);try{for(i=e;i<=u;i++)b[i-e]===void 0&&((g??=[]).push(b[i-e]=M()),a=i-e,y[i]=I(b[i-e],c))}catch(e){if(g)for(r=0;r<g.length;r++)g[r].dispose();throw e}}for(r=0;r<e;r++)y[r]=this.ht[r];for(i=u+1;i<t;i++)y[i]=this.ht[i-_];if(Sr(this,n,t,e,l,u,b,o,s),this.ht=y,this.it=t,this.ot=n,h)for(r=0;r<h.length;r++)h[r].dispose()}}function Er(e,t,n){let r=t,i={H:M(),it:0,wt:0,dt:e,ft:r,ln:[],ht:[],Ot:n?.from,L:n?.fallback},a=vn(Dr.bind(i));return a.l&=-33,pr(a)}function Dr(){this.H.Ke=j();let e=this.dt(),t=this.Ot?.()||0;return I(this.H,Or.bind(this,e,t)),this.ht}function Or(e,t){if(e===0){this.it!==0&&(this.H.dispose(!1),this.ln=[],this.ht=[],this.it=0,this.wt=0),this.L&&!this.ht.length&&(this.ln[0]?.dispose(),this.ht[0]=I(this.ln[0]=M(),this.L));return}let n=t+e,r=this.wt+this.it,i=Math.max(t,this.wt),a=Math.min(n,r),o=Array(e),s=Array(e);for(let e=i;e<a;e++)s[e-t]=this.ln[e-this.wt],o[e-t]=this.ht[e-this.wt];try{for(let e=t;e<n;e++)e>=i&&e<a||(o[e-t]=I(s[e-t]=M(),()=>this.ft(e)))}catch(e){for(let e=t;e<n;e++)(e<i||e>=a)&&s[e-t]&&s[e-t].dispose();throw e}if(this.it===0)this.ln[0]?.dispose();else for(let e=this.wt;e<r;e++)(e<t||e>=n)&&this.ln[e-this.wt].dispose();this.ht=o,this.ln=s,this.wt=t,this.it=e}function kr(e,t,n){return!e||e(t)===e(n)}var Ar=null;function jr(){return Ar!==null&&Ar.stack.length>0}function Mr(e){if(Ar===null)return e();let t=Ar.stack;Ar.stack=[];try{return e()}finally{Ar.stack=t}}function Nr(e,t){if(Ar===null)return t();Ar.stack.push(e);try{return t()}finally{Ar.stack.pop()}}function Pr(e){let t=Ar?.stack[Ar.stack.length-1];if(t===void 0)return e();let n=t.ordered;t.ordered=!0;try{return e()}finally{t.ordered=n}}function Fr(){Ar!==null&&Ar.built++}globalThis[Symbol.for(`barq.shared-sources`)]??=new Map;var Ir=((...e)=>{ki===null&&hr(...e)}),R={sink:null},Lr={frame:null},Rr=Symbol.for(`barq.block`);function z(e){return e[Rr]=!0,e}function zr(e){return typeof e==`function`&&e[Rr]===!0}var Br=class extends Error{origin;constructor(e,t=`\`${e}\` was called with \`undefined\` where its owner is expected, so nothing would dispose the effects and listeners it creates. Pass the owner from \`getOwner()\`, or \`null\` to run without one on purpose.`){super(t),this.origin=e,this.name=`ScopeMissingError`}};function Vr(e,t=!1){let n=/^([A-Z]\w*)\.(\w+)$/.exec(e);return new Br(e,`${n===null?e:`The \`${n[2]}\` prop of \`<${n[1]}>\``} ${t?`is a function that returned`:`was given`} JSX where a value is expected. JSX passed as a prop, as children or stored as a value is built only where it is rendered, so there is no value to read from it here. Render it as a child, \`<span>{props.children}</span>\`, or pass a string, a number or an accessor.`)}function Hr(e,t){if(typeof e!=`function`)return e;if(zr(e))throw Vr(t);let n=e();if(zr(n))throw Vr(t,!0);return n}var Ur=!1;function Wr(){return Ur}var Gr=null;function B(e,t,n,r){let i=t,a=j();if(a===null)return e(i);let o=Zr();R.sink!==null&&R.sink.frame(o,a);let s=_i,c=vi;_i=o,vi=null,Kr=e,qr=i;try{let e=I(o,Jr),t=vi;return t===null?e:yi(e,o,t)}catch(e){throw Gr?.(e,o),ri(o),e}finally{_i=s,vi=c}}var Kr=null,qr=null;function Jr(){let e=Kr,t=qr;return Kr=null,qr=null,e(t)}var Yr=0,Xr={transparent:!0};function Zr(){return M(Xr)}var Qr=nr(null);function $r(e){return{id:e,scopes:0,values:0,ids:0}}function ei(e,t){let n=t.toString(36),r=n.length-1;return e.id+(r===0?``:String.fromCharCode(64+r))+n}function ti(e,t=`scope`,n){Yr++;let r=I(e,Zr),i=e!==null&&t===`branch`&&Ei()?rr(Qr,e):null;if(i!==null){let e=n?.id??ei(i,i.scopes++);n!==void 0&&(n.id=e),ir(Qr,$r(e),r)}return R.sink!==null&&R.sink.scope(r,e,t,e!==null),r}function ni(e,t,n){if(e===void 0)throw new Br(t);return I(e,()=>n(e))}function ri(e){R.sink!==null&&R.sink.disposing(e),e.dispose()}function ii(e,t){I(e,()=>fr(t))}var ai=new Map;function oi(e){let t=ai.get(ki);t===void 0&&(t=new Map,ai.set(ki,t));let n=t.get(e)??0;return t.set(e,n+1),`${e}r${n.toString(36)}`}function si(e=null,t=``){Yr++;let n=oi(t),r=I(e,()=>M({id:n}));return ir(Qr,$r(n),r),ki!==null&&(Oi(ki),ir(Ai,ki,r)),R.sink!==null&&R.sink.scope(r,null,`root`,!1),r}var ci=0;function li(e){ci++;try{e()}finally{ci--}ci===0&&wt()}var ui=Symbol(`context-miss`),di=Symbol(`error-boundary`),fi=new Map;function pi(e){let t=fi.get(e);return t===void 0&&(t=nr(ui),fi.set(e,t)),t}function mi(e,t,n){hi++,ir(pi(t),n,e)}var hi=0;function gi(e,t){return e===null?ui:rr(pi(t),e)}var _i=null,vi=null,yi=null,bi=0;function xi(e,t){bi++;let n=R.sink===null?e:R.sink.traced(e,`render`);jr()&&Ci!==null?Ci(n,t):gr(n,t,Xr)}function Si(e,t,n,r){e===null||e===j()&&re()===null&&!ae(e)?xi(n,r):ni(e,t,()=>xi(n,r))}function V(e,t){let n=j();n===null||re()===null&&!ae(n)?xi(e,t):ni(n,`bindEffect`,()=>xi(e,t))}var Ci=null,wi=!1;function Ti(){let e=globalThis.__BARQ_DATA__;if(e===void 0)return!1;for(let t in e)if(Object.hasOwn(e,t))return!0;return!1}function Ei(){return wi||ki!==null||Di.size!==0||Ti()}var Di=new Map;function Oi(e){let t=Di.get(e);return t===void 0&&(t=new Map,Di.set(e,t)),t}var ki=null,Ai=nr(null);function ji(e){return()=>e}function H(e){return typeof e==`function`?e[Rr]===!0?e:e():e}function Mi(e){if(typeof e!=`function`||e[Rr]===!0)return e;let t=e();return typeof t==`function`&&t[Rr]!==!0?t():t}var Ni=Symbol(`barq-count`),Pi=Symbol(`host`),Fi=null;function Ii(e){Fi!==null&&mi(e,Pi,ui)}var Li=new WeakSet,Ri=[];function zi(e,t,n){if(t!==null)return{site:{host:e,parent:t,anchor:n},out:null};let r=e.sentinel();Li.add(r);let i=e.park();return e.insertRange(i,[r],null),{site:{host:e,parent:null,anchor:r},out:i}}var U=null;function Bi(e,t,n){return t===null?null:e.anchor!==null&&e.host.parentOf(e.anchor)===t?t:n===null?null:U.rangeNodes(n)}function Vi(e){return e.anchor===null?e.parent:e.host.parentOf(e.anchor)}function Hi(e,t){let n=Vi(e);n!==null&&e.host.insertRange(n,t,e.anchor)}var Ui={scope:null,nodes:Ri};function Wi(e,t,n,r,i,a,o=!0){let s=t.claim??null;return t.claim=null,s===null?Gi(e,t,n,r,i,a,null,o):U.activate(e,t,n,r,i,a,s,o)}function Gi(e,t,n,r,i,a,o,s=!0){let c=null;function l(e){return o===null?Mr(e):(c=U.openCursor(o),Nr(c,()=>Pr(e)))}let u=t.host;if(i&2){let i=l(()=>u.row(Ki(u,e,n,r)));return o!==null&&U.evictUnclaimed(o,c),s&&Hi(t,i),{scope:null,nodes:i}}let d=ti(e,a),f={scope:d,nodes:Ri};ii(d,()=>{u.removeRange(sa(u,f.nodes)),f.nodes=Ri});let p=!1;try{f.nodes=I(d,()=>l(()=>u.row(Ki(u,d,n,r)))),p=!0}finally{p||(ri(d),o!==null&&U.release(o))}return o!==null&&U.evictUnclaimed(o,c),s&&Hi(t,f.nodes),f}function Ki(e,t,n,r){return typeof n==`function`?e.toNodes(qi(t,n,r),t):e.toNodes(n,t)}function qi(e,t,n){return Wr()&&Xi(t),t(...n)}var Ji=0,Yi=new WeakMap;function Xi(e){Yi.get(e),Yi.set(e,Ji)}function Zi(e,t,n,r,i){let a=Ui;function o(e){return typeof n==`function`?n:n[e]}function s(t,n){let a=e.claim;a!=null&&U.reconcileKey(e,a,t),Ji++;let s=o(t);if(s==null){let t=e.claim??null;return e.claim=null,t!==null&&U.emptyArm(t),Ui}return Wi(j(),e,s,i,r,`branch`,n)}if(r&1)a=s(Pn(t),!0);else{let n=mr(()=>t());xi(()=>{let e=n();return Pn(()=>s(e,!1))},(t,n)=>{n!==void 0&&n.scope===null&&e.host.removeRange(sa(e.host,n.nodes)),Hi(e,t.nodes),a=t})}r&2&&fr(()=>e.host.removeRange(sa(e.host,a.nodes)))}function Qi(e,t,n=!1){if(zr(e))throw Vr(t,n)}function $i(e,t,n,r,i,a=0){let o=j(),s=Fi===null?null:Fi(e,`branch`);s!==null&&(e=s.host),Qi(r,"The condition of a `<Show>`, `<Match>` or `dynamic`");let{site:c,out:l}=zi(e,t,n);U!==null&&U.claimSite(c,t,n,a,`branch`);let u=c.claim??null;return ni(o,`branch`,()=>Zi(c,r,i,a,ea)),Bi(c,l,u)}var ea=[];function ta(e){if(e===Ni||e===!1||e==null)return e===Ni||e===!1?e:null;let t=typeof e==`function`&&e.length>=1?e:Hr(e,`For.keyed`);return typeof t==`function`?t:t!==!1&&null}function na(e,t,n,r,i,a,o,s=0,c){let l=j(),u=Fi===null?null:Fi(e,`each`);u!==null&&(e=u.host,t=u.sync);let d=ta(a);Qi(i,`For.each`);function f(){let e=i();return Qi(e,`For.each`,!0),e}let{site:p,out:m}=zi(e,n,r);U!==null&&U.claimSite(p,n,r,s,`each`);let h=p.claim??null,g=p.claim??null,_=g===null?null:U.openCursor(g),v=o,y=e.singleRow;function b(t){return e.row(Ki(e,j(),v,t))}function x(t){if(y!==void 0){let e=y(t);if(e!==null)return e}return aa(e.row(e.toNodes(t,j())))}let S=g===null&&jr();return ni(l,`each`,()=>{let n=c==null?void 0:()=>(Ji++,R.sink!==null&&ra(l),_===null?S?Mr(()=>Ki(e,j(),c,ea)):Ki(e,j(),c,ea):U.inRow(_,()=>Ki(e,j(),c,ea))),r;if(d===Ni)r=Er(f,e=>(Ji++,R.sink!==null&&ra(l),_===null?S?aa(Mr(()=>b([e]))):(Wr()&&Xi(v),x(typeof v==`function`?v(e):v)):aa(U.inRow(_,()=>b([e])))),{fallback:n});else{function e(e){return Ji++,R.sink!==null&&ra(l),_===null?S?aa(Mr(()=>b([e]))):(Wr()&&Xi(v),x(typeof v==`function`?v(e):v)):aa(U.inRow(_,()=>b([e])))}function t(e,t){return Ji++,R.sink!==null&&ra(l),_===null?S?aa(Mr(()=>b([e,t]))):(Wr()&&Xi(v),x(typeof v==`function`?v(e,t):v)):aa(U.inRow(_,()=>b([e,t])))}r=_r(f,o.length===1?e:t,{keyed:d??!0,fallback:n})}return la(p,t,r,()=>{let e=_;_=null,e!==null&&(S=!0,p.cold!==!0&&U.strandedRows(e))}),p.claim=null,Bi(p,m,h)})}function ra(e){let t=j();t!==null&&R.sink.scope(t,e,`each`,!1)}var ia=new WeakSet;function aa(e){return e.length===1&&!ia.has(e)?e[0]:e}function oa(e){return Array.isArray(e)}function sa(e,t){if(!ia.has(t))return t;let n=t[0],r=t[t.length-1],i=e.parentOf(n);if(i===null||i!==e.parentOf(r))return t;let a=[];for(let t=n;t!==null&&(a.push(t),t!==r);t=e.nextOf(t));return a}function ca(e,t){let n=[];for(let r of t){if(!oa(r)){n.push(r);continue}let t=sa(e,r);for(let e=0;e<t.length;e++)n.push(t[e])}return n}function la(e,t,n,r){let i=[],a=!0;xi(n,n=>{a&&(a=!1,r());let o=Vi(e);o!==null&&(t(o,e.anchor,i,n),i=n)}),fr(()=>{e.host.removeRange(ca(e.host,i)),i=[]})}function ua(e){if(e.length===0)return[];let t=e.length,n=[],r=[],i=Array(t).fill(-1);for(let a=0;a<t;a++){let t=e[a],o=0,s=n.length;for(;o<s;){let e=o+s>>>1;n[e]<t?o=e+1:s=e}o===n.length?(n.push(t),r.push(a)):(n[o]=t,r[o]=a),o>0&&(i[a]=r[o-1])}let a=Array(n.length),o=r[r.length-1];for(let t=a.length-1;t>=0;t--)a[t]=e[o],o=i[o];return a}function da(e){return typeof e==`string`}function fa(e){return typeof e==`number`}function pa(e){return typeof e==`boolean`}function ma(e){return typeof e==`function`}function ha(e){return typeof e==`function`}function ga(e){return typeof e==`object`&&!!e&&!Array.isArray(e)}function _a(e){return Array.isArray(e)}function va(e){return e==null}function ya(e){if(da(e))return e;if(fa(e))return String(e);if(pa(e))return e?`true`:`false`;if(zr(e))throw Vr(`A text or attribute position`);return String(e)}function ba(e,t,n){return ga(e)?(e[t]=n,!0):!1}var xa=null;function Sa(e){return xa===null?null:xa.claimText(e)}function Ca(e){return typeof e==`string`?e:String(e)}function wa(e,t){switch(e){case`value`:case`defaultValue`:case`textContent`:case`innerText`:case`innerHTML`:return t==null?``:Ca(t);case`checked`:case`indeterminate`:case`selected`:case`open`:case`muted`:return!!t;case`valueAsNumber`:case`currentTime`:case`volume`:case`playbackRate`:case`scrollTop`:case`scrollLeft`:case`selectedIndex`:return t==null?NaN:Number(t);default:return t}}function Ta(e,t,n){let r=e[t];return r===n?!0:typeof r==`number`&&typeof n==`number`?Number.isNaN(r)&&Number.isNaN(n):r instanceof Date&&n instanceof Date&&r.getTime()===n.getTime()}var Ea=new Set([`text`,`search`,`url`,`tel`,`password`,``]);function Da(e){let t=e.tagName;if(t===`TEXTAREA`)return e;if(t!==`INPUT`)return null;let n=e.type??`text`;return Ea.has(n)?e:null}function Oa(e){let t=e.ownerDocument;return t!=null&&t.activeElement===e}function ka(e,t,n){if(t===e){let t=0;for(let r=0;r<n&&r<e.childNodes.length;r++)t+=e.childNodes[r]?.textContent?.length??0;return t}let r=0;function i(e){if(e===t)return r+=n,!0;if(e.nodeType===3)return r+=e.data.length,!1;for(let t of Array.from(e.childNodes))if(i(t))return!0;return!1}return i(e),r}function Aa(e,t){let n=t;function r(e){if(e.nodeType===3){let t=e.data.length;return n<=t?[e,n]:(n-=t,null)}for(let t of Array.from(e.childNodes)){let e=r(t);if(e!==null)return e}return null}return r(e)??[e,e.childNodes.length]}function ja(e){if(!Oa(e))return null;let t=Da(e);if(t!==null){let e=t.selectionStart;return e===null?{control:null,text:null,range:null,refocus:!0}:{control:t,text:{start:e,end:t.selectionEnd??e,direction:t.selectionDirection??`none`},range:null,refocus:!0}}if(!e.isContentEditable)return{control:null,text:null,range:null,refocus:!0};let n=e.ownerDocument?.defaultView?.getSelection?.();if(!n||n.rangeCount===0)return{control:null,text:null,range:null,refocus:!0};let r=n.getRangeAt(0);return e.contains(r.startContainer)?{control:null,text:null,range:{start:ka(e,r.startContainer,r.startOffset),end:ka(e,r.endContainer,r.endOffset)},refocus:!0}:{control:null,text:null,range:null,refocus:!0}}function Ma(e,t){if(t===null)return;t.refocus&&!Oa(e)&&e.focus?.();let{control:n,text:r}=t;if(n!==null&&r!==null){let e=n.value.length,t=Math.min(r.start,e),i=Math.min(r.end,e);(n.selectionStart!==t||n.selectionEnd!==i)&&n.setSelectionRange(t,i,r.direction);return}if(t.range===null)return;let i=e.ownerDocument,a=i?.defaultView?.getSelection?.();if(!a||!i)return;let o=e.textContent?.length??0,[s,c]=Aa(e,Math.min(t.range.start,o)),[l,u]=Aa(e,Math.min(t.range.end,o)),d=i.createRange();d.setStart(s,c),d.setEnd(l,u),a.removeAllRanges(),a.addRange(d)}var Na={value:`value`,checked:`checked`,valueAsNumber:`value`},Pa=new WeakSet,Fa=new WeakSet;function Ia(e,t,n){let r=Na[t];if(r===void 0||t===`value`&&e.nodeName!==`INPUT`)return;let i=r===`checked`?Pa:Fa;i.has(e)||(i.add(e),e.hasAttribute(r)||(typeof n==`boolean`?n&&e.setAttribute(r,``):(typeof n==`string`||typeof n==`number`)&&e.setAttribute(r,String(n))))}var La=new WeakMap;function Ra(e,t){if(e.nodeName===`OPTION`)return e.value===t;if(e.nodeName!==`OPTGROUP`)return!1;for(let n=e.firstChild;n!==null;n=n.nextSibling)if(Ra(n,t))return!0;return!1}function za(e,t){let n=La.get(e);if(n!==void 0){n.wanted=t,n.held=e.value===t;return}if(typeof MutationObserver>`u`)return;let r={wanted:t,held:e.value===t};La.set(e,r);function i(){r.wanted=e.value,r.held=!0}e.addEventListener(`change`,i);let a=new MutationObserver(t=>{if(e.value===r.wanted){r.held=!0;return}let n=t.some(e=>{for(let t of e.removedNodes)if(Ra(t,r.wanted))return!0;return!1});r.held&&!n?r.wanted=e.value:(e.value=r.wanted,r.held=e.value===r.wanted)});a.observe(e,{childList:!0,subtree:!0}),j()!==null&&fr(()=>{a.disconnect(),e.removeEventListener(`change`,i),La.get(e)===r&&La.delete(e)})}function Ba(e,t){let n=e.value!==t;return n&&(e.value=t),e.multiple||za(e,t),n}function Va(e,t,n){let r=wa(t,n);if(t===`value`&&e.nodeName===`SELECT`)return Ba(e,r);if(Ia(e,t,r),Ta(e,t,r))return!1;let i=ja(e);return e[t]=r,Ma(e,i),!0}var Ha=`http://www.w3.org/2000/svg`,Ua=new Set(`class.viewBox.preserveAspectRatio.gradientUnits.gradientTransform.patternUnits.patternContentUnits.patternTransform.clipPathUnits.maskUnits.maskContentUnits.filterUnits.primitiveUnits.spreadMethod.markerWidth.markerHeight.markerUnits.refX.refY.baseFrequency.baseProfile.numOctaves.stdDeviation.tableValues.surfaceScale.specularConstant.specularExponent.diffuseConstant.kernelMatrix.kernelUnitLength.targetX.targetY.edgeMode.stitchTiles.preserveAlpha.xChannelSelector.yChannelSelector.limitingConeAngle.pointsAtX.pointsAtY.pointsAtZ.pathLength.startOffset.textLength.lengthAdjust.systemLanguage.requiredExtensions.requiredFeatures.attributeName.attributeType.calcMode.keyTimes.keySplines.repeatCount.repeatDur.keyPoints.glyphRef.viewTarget.zoomAndPan`.split(`.`)),Wa={"animation-iteration-count":1,"aspect-ratio":1,"border-image-outset":1,"border-image-slice":1,"border-image-width":1,"column-count":1,columns:1,"fill-opacity":1,flex:1,"flex-grow":1,"flex-shrink":1,"flood-opacity":1,"font-weight":1,"grid-area":1,"grid-column":1,"grid-column-end":1,"grid-column-start":1,"grid-row":1,"grid-row-end":1,"grid-row-start":1,"line-clamp":1,"line-height":1,opacity:1,order:1,orphans:1,scale:1,"stop-opacity":1,"stroke-miterlimit":1,"stroke-opacity":1,"tab-size":1,widows:1,"z-index":1,zoom:1},Ga={"input:value":1,"textarea:value":1,"select:value":1,"select:selectedIndex":1,"input:checked":1,"input:indeterminate":1,"option:selected":1,"details:open":1,"dialog:open":1,"audio:currentTime":1,"video:currentTime":1,"audio:volume":1,"video:volume":1,"audio:muted":1,"video:muted":1,"*:scrollTop":1,"*:scrollLeft":1},Ka=new Set([`value`,`selectedIndex`,`checked`,`indeterminate`,`selected`,`open`,`currentTime`,`volume`,`muted`,`scrollTop`,`scrollLeft`]);function qa(e,t){return Ka.has(t)?`*:${t}`in Ga||`${e.toLowerCase()}:${t}`in Ga:!1}var Ja={value:1,checked:1,selected:1,selectedIndex:1,disabled:1,readOnly:1,multiple:1,indeterminate:1,defaultChecked:1,defaultValue:1,innerHTML:1,innerText:1,textContent:1},Ya=new Set([`beforeinput`,`click`,`dblclick`,`contextmenu`,`focusin`,`focusout`,`input`,`keydown`,`keyup`,`mousedown`,`mousemove`,`mouseout`,`mouseover`,`mouseup`,`pointerdown`,`pointermove`,`pointerout`,`pointerover`,`pointerup`,`touchend`,`touchmove`,`touchstart`]),Xa=new Set([`abort`,`blur`,`error`,`focus`,`load`,`mouseenter`,`mouseleave`,`pointerenter`,`pointerleave`,`resize`,`scroll`,`unload`]),Za=new Set,Qa=`__bqs`;function $a(e,t){let n=e===null?ui:gi(e,di);if(n!==ui&&typeof n==`function`)I(null,()=>n(t));else throw t}function eo(e){return e[Qa]??null}var to=new Set,no=new Map,ro=`__bqo`,io=`__bqh`;function ao(e){let t=e[io];return t===void 0?e.parentNode??e.host??null:t.parentNode}function oo(e,t){for(let n=t;n!==null;n=ao(n))if(e.owners.has(n))return n;return null}function so(e,t){Lr.frame===null?I(null,()=>Pn(t)):Lr.frame(e,()=>I(null,()=>Pn(t)))}function co(e,t,n){let r=e[ro],i=e.target,a=(i===null?void 0:i.shadowRoot)==null?i:e.composedPath?.()[0]??i,o=null;if(r!==void 0){if(r===t||!t.contains(r))return;o=r}let s=n.owners.size===1&&n.owners.has(t)?t:oo(n,a);if(s===null||s===o)return;e[ro]=s;let c=`__bq_${e.type}`,l=o===null?a:o===a?ao(o):o,u=!1;try{for(;l!==null;){let n=l[c];if(n&&!l.disabled){u||(u=!0,Object.defineProperty(e,"currentTarget",{configurable:!0,get(){return l??t}}));let r=eo(l);try{Vo(n,`The \`on${e.type}\` handler`),Array.isArray(n)&&Vo(n[0],`The \`on${e.type}\` handler`),so(e,()=>{typeof n==`function`?Vo(n.call(l,e),`The \`on${e.type}\` handler`,!0):Array.isArray(n)&&typeof n[0]==`function`&&Vo(n[0].call(l,n[1],e),`The \`on${e.type}\` handler`,!0)})}catch(e){$a(r,e)}if(e.cancelBubble)return}if(l===s)return;let r=ao(l);if(r===s)return;l=r}}finally{u&&delete e.currentTarget}}function lo(e){return typeof e==`function`||Array.isArray(e)&&typeof e[0]==`function`}var uo=`Capture`;function fo(e){if(e.length<=10||e.charCodeAt(0)!==111||e.charCodeAt(1)!==110||!e.endsWith(uo))return null;let t=e.slice(2,-7).toLowerCase();return t===`gotpointer`||t===`lostpointer`?null:t}function po(e){return typeof e==`function`?e:t=>e[0](e[1],t)}var mo=new Set([`touchend`]);function ho(e,t,n){if(t.listeners.has(n))return;function r(n){return co(n,e,t)}t.listeners.set(n,r),e.addEventListener(n,r,mo.has(n)?{passive:!0}:void 0)}function go(e){if(!to.has(e)){to.add(e);for(let[t,n]of no)ho(t,n,e)}}function _o(e,t=e){let n=no.get(e);n===void 0&&(n={owners:new Map,listeners:new Map,roots:0},no.set(e,n)),n.owners.set(t,(n.owners.get(t)??0)+1);for(let t of to)ho(e,n,t)}function vo(e,t=e){let n=no.get(e);if(n===void 0)return;let r=n.owners.get(t)??0;if(r>1?n.owners.set(t,r-1):n.owners.delete(t),!(n.owners.size>0)){for(let[t,r]of n.listeners)e.removeEventListener(t,r);no.delete(e)}}function yo(e){_o(e),no.get(e).roots++}function bo(e){let t=no.get(e);t!==void 0&&t.roots--,vo(e)}function xo(e){for(let t=0;t<e.length;t++){let n=e[t];Xa.has(n)&&!Za.has(n)&&Za.add(n),go(n)}}var So=new Map,Co=4096;function wo(e){return e.startsWith(`--`)?e:Eo(e)}function To(e,t){return typeof t==`number`&&t!==0&&!(e in Wa)&&!e.startsWith(`--`)?`${t}px`:ya(t)}function Eo(e){let t=So.get(e);if(t===void 0){let n=e.replace(/[A-Z]/g,e=>`-${e.toLowerCase()}`);t=n.startsWith(`ms-`)?`-${n}`:n,So.size>=Co&&So.clear(),So.set(e,t)}return t}var Do=new Set([`contenteditable`,`contentEditable`,`draggable`,`spellcheck`,`spellCheck`]);function Oo(e){return e.startsWith(`aria-`)||Do.has(e)}function ko(e,t,n,r){if(n===r&&arguments.length>3)return r;if(n instanceof Node)throw new Br(`setAttr ${t}`,`The \`${t}\` attribute on \`<${e.localName}>\` was given a DOM node, and an attribute can only hold text. This happens when JSX passed as a prop or as children is called and its result is written into an attribute, as in \`${t}={props.icon()}\`. Render it as a child, \`<span>{props.icon}</span>\`, or pass a string.`);return typeof n==`function`&&e.localName,pa(n)?Oo(t)?(e.setAttribute(t,n?`true`:`false`),n):(n?e.setAttribute(t,``):e.removeAttribute(t),n):va(n)?(e.removeAttribute(t),n):(e.setAttribute(t,ya(n)),n)}var Ao=Symbol(),jo=Symbol();function Mo(e,t,n,r){if(n===r&&arguments.length>3)return r;if(t===`innerHTML`&&r===void 0&&typeof n==`string`&&Es!==null&&jr()&&Es.parsesTo(e,n))return n;if(t===`textContent`&&(typeof n==`string`||typeof n==`number`)){let t=e.firstChild;if(n!==``&&t!==null&&t.nodeType===3&&t.nextSibling===null)return t.data=typeof n==`string`?n:String(n),n}return ba(e,t,n===void 0?wa(t,n):n),n}var No=Object.assign(Mo,{[Ao]:!0});function Po(e,t,n){return Va(e,t,n),n}function Fo(e,t,n,r){if(n===r&&typeof n==`string`)return r;let i=ns(n);if(i===r)return r;let a=e,o=r===void 0?a.$$class??null:r,s=e.getAttribute(`class`);if(r===void 0){if(i===null&&s===null&&a.$$class===void 0)return null;a.$$class=i}else a.$$class!==void 0&&(a.$$class=i);if(s===o)return i===null?e.removeAttribute(`class`):e.setAttribute(`class`,i),i;let c=e.classList,l=Io(i);for(let e of Io(o))l.has(e)||c.remove(e);for(let e of l)c.add(e);return i===null&&c.length===0&&e.removeAttribute(`class`),i}function Io(e){let t=new Set;if(e===null)return t;for(let n of e.split(/[ \t\n\f\r]+/))n!==``&&t.add(n);return t}function Lo(e,t,n,r){let i=e.style;if(!i)return r;if(ga(n))return da(r)&&e.removeAttribute(`style`),ts(i,n,es(r)?r:null);if(da(n))return n!==r&&e.setAttribute(`style`,n),n;if(da(r))e.removeAttribute(`style`);else if(es(r))for(let e in r)i.removeProperty(e)}var Ro=Object.assign(Lo,{[jo]:$o});function zo(e,t,n,r){if(!ga(n))return r;let i=n.__html??``;return r===void 0&&Es!==null&&jr()&&Es.parsesTo(e,i)||i!==r&&(e.innerHTML=i),i}function Bo(e,t,n,r){return Ho(e,n),r}function Vo(e,t,n=!1){if(zr(e))throw Vr(t,n)}function Ho(e,t){let n=[];function r(t){if(Vo(t,"A `ref`"),ma(t)){let r=t(e);Vo(r,"A `ref`",!0),typeof r==`function`&&n.push(r)}else ga(t)&&`current`in t&&ba(t,`current`,e)}if(_a(t))for(let e of t)r(e);else r(t);return n}function Uo(e,t){let n=j(),r=Ho(e,t);r.length!==0&&n!==null&&ni(n,`ref`,()=>{fr(()=>{for(let e of r)e()})})}function Wo(e,t,n,r){let i=j();Vo(n,`The \`on${t}\` handler`);let a=Go(i,e,n);e.addEventListener(t,a,r),i!==null&&ni(i,`listen`,()=>{fr(()=>e.removeEventListener(t,a,r))})}function Go(e,t,n){return function(r){try{so(r,()=>{Vo(n.call(t,r),`The \`on${r.type}\` handler`,!0)})}catch(t){$a(e,t)}}}function Ko(e,t,n,r=j()){Vo(n,`The \`on${t}\` handler`),Array.isArray(n)&&Vo(n[0],`The \`on${t}\` handler`),e[`__bq_${t}`]=n,e[Qa]=r,n!==void 0&&go(t)}function qo(e,t,n,r){let i=j();if(zr(r))throw Vr(`The \`${n}\` attribute on \`<${e.localName}>\``);if(!ha(r)){t(e,n,r,void 0);return}let a=t[jo],o=t[Ao]===!0,s=()=>Jo(r(),n,o),c;Si(i,`setProp`,a===void 0?s:()=>a(s()),r=>{c=t(e,n,r,c)})}function Jo(e,t,n){if(typeof e!=`function`)return e;if(zr(e))throw Vr(`The \`${t}\` attribute`,!0);if(n===!0)return e;let r=e();if(zr(r))throw Vr(`The \`${t}\` attribute`,!0);return r}function Yo(e,t,n){return e===`class`||e===`className`?Fo:e===`style`?Ro:e===`ref`?Bo:e===`dangerouslySetInnerHTML`?zo:!t&&qa(n,e)?Po:!t&&e in Ja?No:ko}function Xo(e,t){let n=fo(e);return n===null?e[0]===`o`&&e[1]===`n`?`on:${e.slice(2).toLowerCase()}`:Zo(e,t):`oncapture:${n}`}function Zo(e,t){let n=e===`className`?`class`:e===`htmlFor`?`for`:e;return t&&!Ua.has(n)&&(n=Eo(n)),n}var Qo=Symbol(`barq-style-map`);function $o(e){if(typeof e!=`object`||!e||Array.isArray(e))return e;let t=null;for(let n in e){let r=e[n];ha(r)&&(t??={...e},t[n]=r())}return t===null?e:t}function es(e){return typeof e==`object`&&!!e&&Qo in e}function ts(e,t,n){let r=Object.defineProperty({},Qo,{value:!0});for(let i in t){let a=t[i],o=wo(i);if(ha(a)){xi(a,t=>{ss(e,o,t)});continue}if(a==null||a===!1)continue;let s=To(o,a);r[o]=s,n&&n[o]===s||e.setProperty(o,s)}if(n)for(let t in n)t in r||e.removeProperty(t);return r}function ns(e){return va(e)||e===!1?null:da(e)?e:_a(e)||ga(e)?rs(``,e):null}function rs(e,t){if(_a(t)){let n=e;for(let e=0;e<t.length;e++)n=rs(n,t[e]);return n}if(ga(t)){let n=e;for(let e in t)t[e]&&(n+=(n?` `:``)+e);return n}if(typeof t!=`string`&&typeof t!=`number`||t===``||t===0)return e;let n=String(t);return e?`${e} ${n}`:n}var is=Symbol.for(`barq.ssr.html`);function as(e){return typeof e==`object`&&!!e&&e[is]===!0&&typeof e.t==`string`}function os(e){let t=document.createElement(`template`);return t.innerHTML=e.t,Array.from(t.content.childNodes)}function ss(e,t,n){n==null||n===!1?e.removeProperty(t):e.setProperty(t,To(t,n))}var cs=new WeakMap;function ls(e){if(e.firstChild===null){let t=cs.get(e);return t===void 0?[]:t.slice()}let t=[];for(;e.firstChild;)t.push(e.firstChild),e.removeChild(e.firstChild);return cs.set(e,t),t.slice()}function us(e,t,n){let r=[];function i(e){if(e==null||typeof e==`boolean`)return;if(e instanceof DocumentFragment){for(let t of ls(e))r.push(t);return}if(e instanceof Node){r.push(e);return}if(as(e)){for(let t of os(e))r.push(t);return}if(typeof e==`function`){if(zr(e)){i(ws(e,n));return}for(let t of ks(e,n))r.push(t);return}if(Array.isArray(e)){for(let t=0;t<e.length;t++)i(e[t]);return}let a=`${e}`,o=t[r.length];o&&o.nodeType===3&&o.data===a?r.push(o):r.push(Sa(a)??document.createTextNode(a))}return i(e),r}function ds(e,t,n,r){let i=n.length,a=t.length,o=i,s=0,c=0,l=null;for(;s<a||c<o;)if(t[s]===n[c])s++,c++;else{for(;t[a-1]===n[o-1];)a--,o--;if(a===s){let t=o<i?c?n[c-1].nextSibling:n[o-c]:r;for(;c<o;)e.insertBefore(n[c++],t)}else if(o===c)for(;s<a;)l&&l.has(t[s])||t[s].remove(),s++;else if(t[s]===n[o-1]&&n[c]===t[a-1]){let r=t[--a].nextSibling;e.insertBefore(n[c++],t[s++].nextSibling),e.insertBefore(n[--o],r),t[a]=n[o]}else{if(!l){l=new Map;for(let e=c;e<o;e++)l.set(n[e],e)}let r=l.get(t[s]);if(r===void 0)t[s++].remove();else if(r<c||r>=o)s++;else{let i=1,o;for(;s+i<a&&(o=l.get(t[s+i]))!==void 0&&o===r+i;)i++;if(i>r-c){let i=t[s];for(;c<r;)e.insertBefore(n[c++],i)}else e.replaceChild(n[c++],t[s++])}}}}var fs=[];function ps(e){let t=e.length;if(t===0)return;let n=e[0].parentNode;if(n!==null&&t===n.childNodes.length&&ms(n,e))n.textContent=``;else for(let n=0;n<t;n++)e[n].parentNode?.removeChild(e[n])}function ms(e,t){for(let n=0;n<t.length;n++)if(t[n].parentNode!==e)return!1;return!0}function hs(e,t,n){return typeof e==`string`||typeof e==`number`?e:us(e,t,n)}function gs(e,t,n,r){let i;if(typeof t==`string`||typeof t==`number`){if(n.length===1&&n[0].nodeType===3)return vs(n[0],t),n;if(r===null&&n.length===0&&e.firstChild===null){ys(e,t);let n=e.firstChild;return n===null?fs:[n]}i=[_s(t)]}else i=t;if(n.length===0){for(let t=0;t<i.length;t++)e.insertBefore(i[t],r);return i}return i.length===0?(ps(n),fs):(ds(n[0].parentNode??e,n,i,r),i)}function _s(e){return document.createTextNode(e)}function vs(e,t){e.data=t}function ys(e,t){typeof t==`number`?e.appendChild(_s(t)):e.textContent=t}var bs=Symbol(`barq-sole-text`);function xs(e,t){if(t!==bs)return t;let n=e.firstChild;return n!==null&&n.nodeType===3?[n]:fs}function Ss(e,t,n,r){let i=fs;Si(r,`insert`,()=>{let n=j();R.sink!==null&&R.sink.blockEnter(`insert`,r);let a=Ts(ws(t,n),n);return R.sink!==null&&R.sink.blockExit(`insert`),typeof a==`string`||typeof a==`number`?a:us(a,xs(e,i),n??r)},t=>{i=Cs(e,t,i,n)})}function Cs(e,t,n,r){let i=typeof t==`string`||typeof t==`number`;if(n===bs){let r=e.firstChild;if(i&&r!==null&&r.nodeType===3)return vs(r,t),n;n=xs(e,n)}return i&&r===null&&n.length===0&&e.firstChild===null?(ys(e,t),e.firstChild===null?fs:bs):gs(e,t,n,r)}function ws(t,n){if(!zr(t))return t(n);try{return Pn(()=>t(n))}catch(r){if(!(r instanceof e))throw r;return t(n)}}function Ts(e,t){for(;typeof e==`function`&&!zr(e);)e=e(t);return e}function W(e,t,n,r){if(Es!==null&&jr()&&Es.insertClaimed(e,t,n??null,r))return;let i=j(),a=n??null;if(typeof t==`function`&&zr(t)){let a=t;R.sink!==null&&R.sink.blockEnter(`insert`,i);try{t=ws(a,i)}finally{R.sink!==null&&R.sink.blockExit(`insert`)}if(typeof t==`function`){W(e,t,n,r);return}}if(typeof t==`function`)Ss(e,t,a,i);else if(t!=null&&t!==!0&&t!==!1){if(t instanceof Node)e.insertBefore(t,a);else if(as(t))for(let n of os(t))e.insertBefore(n,a);else if(Array.isArray(t)){let n=js(t,i);for(let t=0;t<n.length;t++)e.insertBefore(n[t],a)}else{let n=t;if(a===null&&n!==``&&e.firstChild===null){ys(e,n);return}e.insertBefore(_s(n),a)}}}var Es=null;function G(e,t,n,r=!1){let i=j(),a=e.namespaceURI===Ha,o={},s={},c={},l=new Set,u=!0,d=r,f={};function p(t,n){let r=fo(t);if(r!==null||t[0]===`o`&&t[1]===`n`){let a=r??t.slice(2).toLowerCase();if(r===null&&Ya.has(a))Ko(e,a,lo(n)?n:void 0,i);else{if(!lo(n)){let n=s[t];n&&(e.removeEventListener(a,n,r!==null),delete s[t])}else if(s[t]===void 0){let n=Go(i,e,function(e){let n=c[t];return n===void 0?void 0:po(n).call(this,e)});s[t]=n,e.addEventListener(a,n,r!==null),i!==null&&!l.has(t)&&(l.add(t),ni(i,`spread`,()=>{fr(()=>{let n=s[t];n!==void 0&&e.removeEventListener(a,n,r!==null)})}))}lo(n)?c[t]=n:delete c[t]}o[t]=n}else o[t]=Yo(t,a,e.tagName)(e,Zo(t,a),n,o[t])}function m(e){return fo(e)!==null||e[0]===`o`&&e[1]===`n`}let h={},g={};function _(){let r=typeof t==`function`?t():t,i={};g={};for(let t in r){if(t===`children`||n!=null&&n.includes(Xo(t,a)))continue;let o=r[t];if(t===`ref`||m(t)){i[t]=o;continue}Vo(o,`The \`${t}\` prop in a spread`),!a&&qa(e.tagName,t)&&(g[t]=o);let s=ha(o)?o():o;ha(s)&&(Vo(s,`The \`${t}\` prop in a spread`,!0),s=s()),i[t]=t===`style`?$o(s):s}return i}if(d){let t=Ds.get(e)??[];t.push(()=>{d=!1;for(let e in f)p(e,f[e]);f={}}),Ds.set(e,t)}xi(_,t=>{for(let e in o)e in t||(p(e,null),delete o[e]);d&&(f={});for(let n in t){if(n===`ref`){u&&I(i,()=>Uo(e,t[n]));continue}if(d&&(n===`value`||n===`selectedIndex`)){f[n]=t[n];continue}let r=g[n];!u&&n in o&&typeof r==`function`&&h[n]===r&&Object.is(o[n],t[n])||(r!==void 0&&(h[n]=r),p(n,t[n]))}u=!1})}var Ds=new WeakMap;function Os(e){return typeof e==`function`||_a(e)&&e.some(Os)}function ks(e,t){let n=null,r=fs,i=As,a=!1,o=!1;function s(e){if(typeof e!=`object`){let t=String(e);if(n===null){n=Sa(t)??document.createTextNode(t);return}r.length>0&&(ps(r),r=fs),n.data!==t&&(n.data=t);return}if(n===null){n=document.createTextNode(``),r=e;return}n.data!==``&&(n.data=``);let t=n.parentNode;r=t===null?e:gs(t,e,r,n)}xi(()=>{let n=j(),a=hs(Ts(e(n),n),r,t);return o||(i=a),a},e=>{if(!o){a=!0;return}let t=e===i;i=As,t||s(e)}),o=!0;let c=i;return a&&(i=As),c!==As&&s(c),n??=document.createTextNode(``),Li.add(n),r.length===0?[n]:[...r,n]}var As=Symbol(`barq-unresolved`);function js(e,t=j()){if(e==null||e===!0||e===!1)return[];if(e instanceof DocumentFragment)return ls(e);if(e instanceof Node)return[e];if(as(e))return os(e);if(typeof e==`function`){if(R.sink!==null&&R.sink.blockEnter(`children`,t),!zr(e))return R.sink!==null&&R.sink.blockExit(`children`),ks(e,t);let n=ws(e,t);return R.sink!==null&&R.sink.blockExit(`children`),js(n,t)}if(Array.isArray(e)){let n=[];for(let r=0;r<e.length;r++){let i=js(e[r],t);for(let e=0;e<i.length;e++)n.push(i[e])}return n}let n=`${e}`;return[Sa(n)??document.createTextNode(n)]}function Ms(e,t,n){t.textContent=``;let r=si(n?.owner??null,n?.renderId);Ii(r),ii(r,()=>{t.textContent=``}),yo(t);try{Mr(()=>{li(()=>{I(r,()=>{Ps(r,typeof e==`function`?e():e,t)})})})}catch(e){throw ri(r),bo(t),e}let i=!1;return()=>{ri(r),i||(i=!0,bo(t))}}function Ns(){return jr()?16:void 0}function Ps(e,t,n){if(t!=null&&typeof t!=`boolean`){if(t instanceof Node)t.parentNode!==n&&n.appendChild(t);else if(typeof t==`function`)W(n,t,null,Ns());else if(as(t))for(let e of os(t))n.appendChild(e);else if(Array.isArray(t)){if(t.some(Os)||jr()){W(n,t,null,Ns());return}let r=Pr(()=>js(t,e)),i=null;for(let e=r.length;e--;){let t=r[e];(t.parentNode!==n||t.nextSibling!==i)&&n.insertBefore(t,i),i=t}}else jr()?W(n,t,null,16):n.appendChild(document.createTextNode(String(t)))}}function K(e,t=!1,n=!1){let r=null;function i(){if(t!==!1){let n=document.createElement(`template`);n.innerHTML=t===2?`<math>${e}</math>`:`<svg>${e}</svg>`;let r=n.content.firstChild?.firstChild;if(!r)throw Error(`\`template\` was given ${t===2?`MathML`:`SVG`} markup that parses to no element: ${JSON.stringify(e)}. Nothing can be cloned from it, so the component cannot render. Pass markup with one root element, such as \`<circle r="4"></circle>\`.`);return r}let n=document.createElement(`template`);n.innerHTML=e;let r=n.content.firstChild;if(!r)throw Error(`\`template\` was given markup that parses to no node: ${JSON.stringify(e)}. Nothing can be cloned from it, so the component cannot render. Pass markup with one root element, such as \`<div></div>\`.`);return r}return()=>{if(r||=i(),R.sink!==null&&R.sink.clone(e,j()),Es!==null){if(jr()){let e=Es.claimTemplate(r,n);if(e!==null)return e}Fr()}return r.cloneNode(!0)}}function Fs(e,t,n){(t.parentNode!==e||t.nextSibling!==n)&&e.insertBefore(t,n)}function Is(e,t,n){let r=n;for(let n=t.length;n--;)Fs(e,t[n],r),r=t[n]}function Ls(e){for(let t=0;t<e.length;t++){let n=e[t];if(n.nodeType===1||!Li.has(n))continue;let r=[document.createTextNode(``),...e];return ia.add(r),r}return e}var Rs={sentinel:()=>document.createTextNode(``),park:()=>document.createDocumentFragment(),isPark:e=>e.nodeType===11,parentOf:e=>e.parentNode,nextOf:e=>e.nextSibling,prevOf:e=>e.previousSibling,firstOf:e=>e.firstChild,lastOf:e=>e.lastChild,row:Ls,toNodes:js,insertRange:Is,removeRange:ps,owns:e=>e instanceof Node,singleRow:e=>e instanceof Node&&e.nodeType===1?e:null},zs=[];function Bs(e,t,n){if(t!==null||e.childNodes.length!==n.length)return!1;for(let t=0;t<n.length;t++){let r=n[t];if(oa(r)||r.parentNode!==e)return!1}return!0}function Vs(e){return oa(e)?e[0]:e}function Hs(e){e.parentNode?.removeChild(e)}function Us(e,t){if(!oa(e)){t(e);return}let n=sa(Rs,e);for(let e=0;e<n.length;e++)t(n[e])}function Ws(e,t,n,r){let i=Math.min(n.length,r.length),a=0;for(;a<i&&n[a]===r[a];)a++;let o=n.length,s=r.length;for(;o>a&&s>a&&n[o-1]===r[s-1];)o--,s--;for(;o-a>1&&s-a>1&&n[a]===r[s-1]&&r[a]===n[o-1]&&Gs(e,n[a],n[o-1]);){for(a++,o--,s--;a<o&&a<s&&n[a]===r[a];)a++;for(;o>a&&s>a&&n[o-1]===r[s-1];)o--,s--}let c=a===0&&o===n.length?n:n.slice(a,o),l=a===0&&s===r.length?r:r.slice(a,s),u=c;if(c.length>0){if(l.length===0)a===0&&o===n.length&&Bs(e,t,c)?e.textContent=``:ps(ca(Rs,c)),u=zs;else{let r=new Set(l),i=0;for(let e=0;e<c.length;e++)r.has(c[e])&&i++;if(i===0)a===0&&o===n.length&&Bs(e,t,c)?e.textContent=``:ps(ca(Rs,c)),u=zs;else for(let e of c)r.has(e)||Us(e,Hs)}}if(l.length>0){let n=t;for(let e=s;e<r.length;e++){let t=Vs(r[e]);if(t!==void 0){n=t;break}}Ks(e,n,u,l)}}function Gs(e,t,n){let r=oa(t)?sa(Rs,t):[t],i=oa(n)?sa(Rs,n):[n];if(r.length===0||i.length===0)return!1;let a=i[i.length-1].nextSibling,o=r[0];for(let t=0;t<i.length;t++)e.insertBefore(i[t],o);for(let t=0;t<r.length;t++)e.insertBefore(r[t],a);return!0}function Ks(e,t,n,r){let i=r.length;if(n.length===0){let n=t;for(let t=i-1;t>=0;t--){let i=r[t];if(!oa(i)){Fs(e,i,n),n=i;continue}let a=sa(Rs,i);for(let t=a.length-1;t>=0;t--)Fs(e,a[t],n),n=a[t]}return}let a=new Map;for(let e=0;e<n.length;e++)a.set(n[e],e);let o=Array(i);for(let e=0;e<i;e++)o[e]=a.get(r[e])??-1;let s=ua(o.filter(e=>e!==-1)),c=s.length-1,l=t;for(let t=i-1;t>=0;t--){let n=r[t],i=Vs(n);if(i!==void 0){if(o[t]!==-1&&c>=0&&s[c]===o[t])c--;else if(!oa(n))e.insertBefore(n,l);else{let t=sa(Rs,n);for(let n=0;n<t.length;n++)e.insertBefore(t[n],l)}l=i}}}function q(e,t,n,r,i){return $i(Rs,e,t,n,r,i)}function J(e,t,n,r,i,a,o){return na(Rs,Ws,e,t,n,r,i,a,o)}var qs=`0 0 24 24`;function Y(e){function t(){return e.size?.()??24}function n(){return e.strokeWidth?.()??2}let r={};for(let t in e){if(!t.startsWith(`data-`))continue;let n=e[t];r[t]=typeof n==`function`?n:()=>n}return{...r,xmlns:`http://www.w3.org/2000/svg`,viewBox:qs,fill:`none`,strokeLinecap:`round`,strokeLinejoin:`round`,width:t,height:t,stroke:()=>e.color?.()??`currentColor`,strokeWidth:()=>{if(e.absoluteStrokeWidth?.()!==!0)return n();let r=t(),i=typeof r==`number`?r:Number.parseFloat(r);return!Number.isFinite(i)||i===0?n():(typeof n()==`number`?n():Number.parseFloat(String(n())))*24/i},"aria-hidden":()=>e[`aria-hidden`]?.()??(e[`aria-label`]?.()===void 0&&e[`aria-labelledby`]?.()===void 0||void 0),"aria-label":()=>e[`aria-label`]?.(),"aria-labelledby":()=>e[`aria-labelledby`]?.(),role:()=>e.role?.(),id:()=>e.id?.(),"data-slot":()=>e[`data-slot`]?.(),"data-testid":()=>e[`data-testid`]?.(),class:()=>e.class?.()??e.className?.(),style:()=>e.style?.()}}var Js=K(`<svg><path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/></svg>`);function Ys(e){let t=Js();return G(t,()=>Y(e)),t}var Xs=K(`<svg><path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/></svg>`);function Zs(e){let t=Xs();return G(t,()=>Y(e)),t}var Qs=K(`<svg><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>`);function $s(e){let t=Qs();return G(t,()=>Y(e)),t}var ec=K(`<svg><path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/></svg>`);function tc(e){let t=ec();return G(t,()=>Y(e)),t}var nc=K(`<svg><path d="M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401"/></svg>`);function rc(e){let t=nc();return G(t,()=>Y(e)),t}var ic=K(`<svg><rect x="14" y="3" width="5" height="18" rx="1"/><rect x="5" y="3" width="5" height="18" rx="1"/></svg>`);function ac(e){let t=ic();return G(t,()=>Y(e)),t}var oc=K(`<svg><path d="M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z"/></svg>`);function sc(e){let t=oc();return G(t,()=>Y(e)),t}var cc=K(`<svg><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>`);function lc(e){let t=cc();return G(t,()=>Y(e)),t}var uc=K(`<svg><path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/></svg>`);function dc(e){let t=uc();return G(t,()=>Y(e)),t}var fc=K(`<svg><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>`);function pc(e){let t=fc();return G(t,()=>Y(e)),t}var mc=K(`<svg><path d="M12 19h8"/><path d="m4 17 6-6-6-6"/></svg>`);function hc(e){let t=mc();return G(t,()=>Y(e)),t}var gc=K(`<svg><path d="M15.914 4a1.5 1.5 0 00-2.474-1.561l-9 9A1.5 1.5 0 005.5 14h4.002a.5.5 0 01.471.666L8.086 20a1.5 1.5 0 002.475 1.56l9-9A1.5 1.5 0 0018.5 10h-3.997a.5.5 0 01-.472-.667z"/></svg>`);function _c(e){let t=gc();return G(t,()=>Y(e)),t}var vc=class extends Error{constructor(e=`GraphQL indexer is not enabled on this node`){super(e),this.name=`IndexerUnavailableError`}};function yc(){let e=new URLSearchParams(window.location.search).get(`node`);return e&&/^https?:\/\//i.test(e)?e.replace(/\/+$/,``):``}function bc(){return yc()}async function xc(e,t){let n=await fetch(`${yc()}/graphql`,{method:`POST`,headers:{"content-type":`application/json`,accept:`application/json`},body:JSON.stringify({query:e,variables:t})});if(n.status===404||n.status===405)throw new vc;if(!n.ok)throw Error(`GraphQL request failed (HTTP ${n.status})`);let r=await n.json();if(r.errors&&r.errors.length>0&&!r.data)throw Error(r.errors.map(e=>e.message).join(`; `));if(!r.data)throw Error(`Empty GraphQL response`);return r.data}async function Sc(){try{let e=await fetch(`${yc()}/info`);if(!e.ok)return null;let t=await e.json(),n=t.nodeVersion??`development`,r=t.nodeChains??[],i=null;try{let e=await fetch(`${yc()}/chainweb/0.0/${encodeURIComponent(n)}/cut`);if(e.ok){let t=await e.json();typeof t.height==`number`&&(i=t.height)}}catch{}return{networkId:n,chains:r,height:i}}catch{return null}}function Cc(e){if(!e)return``;let t=e.trim();if(t.startsWith(`"`)&&t.endsWith(`"`))try{let e=JSON.parse(t);if(typeof e==`string`)return e}catch{}return e}function wc(e){if(!e)return``;try{return JSON.stringify(JSON.parse(e),null,2)}catch{return e}}function Tc(e){let t=e.cmd.payload.__typename===`ContinuationPayload`||!!e.cmd.payload.pactId,n=t?`cont ${e.cmd.payload.pactId??``} (step ${e.cmd.payload.step??0})`:Cc(e.cmd.payload.code).replace(/\s+/g,` `).trim(),r=`pending`;return(e.result.__typename===`TransactionResult`||e.result.block)&&(r=e.result.badResult?`failure`:`success`),{hash:e.hash,chainId:Number(e.cmd.meta.chainId),sender:e.cmd.meta.sender,creationTime:e.result.block?.creationTime??e.cmd.meta.creationTime,gasLimit:Number(e.cmd.meta.gasLimit??0),gasPrice:e.cmd.meta.gasPrice??`0`,gas:Number(e.result.gas??0),status:r,codePreview:n.slice(0,120),kind:t?`cont`:`exec`,blockHash:e.result.block?.hash??null,blockHeight:e.result.block?Number(e.result.block.height):null,eventCount:Number(e.result.eventCount??0)}}var Ec=`
  hash
  cmd {
    meta { chainId sender creationTime gasLimit gasPrice }
    payload {
      __typename
      ... on ExecutionPayload { code }
      ... on ContinuationPayload { pactId step }
    }
  }
  result {
    __typename
    ... on TransactionResult {
      goodResult
      badResult
      gas
      eventCount
      block { hash height creationTime }
    }
    ... on TransactionMempoolInfo { status }
  }
`;async function Dc(){let e=await xc(`
    query ExplorerOverview {
      networkInfo {
        networkId
        apiVersion
        coinsInCirculation
        transactionCount
        numberOfChains
        nodeChains
        countersOfEachChain {
          chainId
          blocksCount
          transactionCount
          totalGasUsedInKda
        }
      }
      lastBlockHeight
      blocksFromDepth(minimumDepth: 0, first: 12) {
        edges {
          node {
            hash
            chainId
            height
            creationTime
            payloadHash
            totalGasUsedInKda
            transactions(first: 1) { totalCount }
          }
        }
      }
      transactions(first: 12) {
        edges { node { ${Ec} } }
      }
    }
  `),t=(e.blocksFromDepth?.edges??[]).map(({node:e})=>({hash:e.hash,chainId:Number(e.chainId),height:Number(e.height),creationTime:e.creationTime,payloadHash:e.payloadHash,totalGasUsedInKda:e.totalGasUsedInKda,txCount:e.transactions.totalCount}));return{networkInfo:e.networkInfo,lastBlockHeight:Number(e.lastBlockHeight??0),blocks:t,transactions:e.transactions.edges.map(({node:e})=>Tc(e))}}async function Oc(e){let t=e.first??25,n=e.chainId?[e.chainId]:null;if(e.height!==null&&e.height!==void 0&&Number.isFinite(e.height)){let r=(await xc(`
      query BlocksAtHeight($h: Int!, $chainIds: [String!], $first: Int, $after: String) {
        blocksFromHeight(startHeight: $h, endHeight: $h, chainIds: $chainIds, first: $first, after: $after) {
          totalCount
          pageInfo { hasNextPage endCursor }
          edges {
            node {
              hash
              chainId
              height
              creationTime
              payloadHash
              totalGasUsedInKda
              transactions(first: 1) { totalCount }
            }
          }
        }
      }
    `,{h:e.height,chainIds:n,first:t,after:e.after??null})).blocksFromHeight;return{items:r.edges.map(({node:e})=>({hash:e.hash,chainId:Number(e.chainId),height:Number(e.height),creationTime:e.creationTime,payloadHash:e.payloadHash,totalGasUsedInKda:e.totalGasUsedInKda,txCount:e.transactions.totalCount})),totalCount:r.totalCount,hasNextPage:r.pageInfo.hasNextPage,endCursor:r.pageInfo.endCursor}}let r=(await xc(`
    query BlocksList($chainIds: [String!], $first: Int, $after: String) {
      blocksFromDepth(minimumDepth: 0, chainIds: $chainIds, first: $first, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges {
          node {
            hash
            chainId
            height
            creationTime
            payloadHash
            totalGasUsedInKda
            transactions(first: 1) { totalCount }
          }
        }
      }
    }
  `,{chainIds:n,first:t,after:e.after??null})).blocksFromDepth;return r?{items:r.edges.map(({node:e})=>({hash:e.hash,chainId:Number(e.chainId),height:Number(e.height),creationTime:e.creationTime,payloadHash:e.payloadHash,totalGasUsedInKda:e.totalGasUsedInKda,txCount:e.transactions.totalCount})),totalCount:r.totalCount,hasNextPage:r.pageInfo.hasNextPage,endCursor:r.pageInfo.endCursor}:{items:[],totalCount:0,hasNextPage:!1,endCursor:null}}async function kc(e){let t=(await xc(`
    query BlockDetail($hash: String!) {
      block(hash: $hash) {
        hash
        chainId
        height
        creationTime
        payloadHash
        powHash
        difficulty
        nonce
        coinbase
        totalGasUsedInKda
        parent { hash height }
        neighbors { chainId hash }
        transactions(first: 50) {
          totalCount
          edges { node { ${Ec} } }
        }
        events(first: 50) {
          totalCount
          edges {
            node {
              qualifiedName
              moduleName
              name
              parameterText
              chainId
              height
              requestKey
              orderIndex
            }
          }
        }
      }
    }
  `,{hash:e})).block;return t?{hash:t.hash,chainId:Number(t.chainId),height:Number(t.height),creationTime:t.creationTime,payloadHash:t.payloadHash,powHash:t.powHash,difficulty:String(t.difficulty),nonce:t.nonce,coinbase:t.coinbase,totalGasUsedInKda:t.totalGasUsedInKda,parent:t.parent?{hash:t.parent.hash,height:Number(t.parent.height)}:null,neighbors:t.neighbors,transactions:t.transactions.edges.map(({node:e})=>Tc(e)),txTotal:t.transactions.totalCount,events:t.events.edges.map(({node:e})=>({qualifiedName:e.qualifiedName,moduleName:e.moduleName,name:e.name,parameterText:e.parameterText,chainId:Number(e.chainId),height:Number(e.height),requestKey:e.requestKey,orderIndex:Number(e.orderIndex)})),eventTotal:t.events.totalCount}:null}async function Ac(e){let t=e.first??25;if(e.codeSearch&&e.codeSearch.trim().length>0){let n=(await xc(`
      query TxByCode($code: String!, $first: Int, $after: String) {
        transactionsByPactCode(pactCode: $code, first: $first, after: $after) {
          pageInfo { hasNextPage endCursor }
          edges {
            node {
              requestKey
              chainId
              height
              creationTime
              code
              badResult
              gas
            }
          }
        }
      }
    `,{code:e.codeSearch.trim(),first:t,after:e.after??null})).transactionsByPactCode;return{items:n.edges.map(({node:e})=>({hash:e.requestKey,chainId:Number(e.chainId),sender:``,creationTime:e.creationTime,gasLimit:0,gasPrice:`0`,gas:Number(e.gas??0),status:e.badResult?`failure`:`success`,codePreview:Cc(e.code).replace(/\s+/g,` `).trim().slice(0,120),kind:`exec`,blockHash:null,blockHeight:Number(e.height),eventCount:0})),totalCount:n.edges.length,hasNextPage:n.pageInfo.hasNextPage,endCursor:n.pageInfo.endCursor}}let n=(await xc(`
    query TxList($chainId: String, $accountName: String, $first: Int, $after: String) {
      transactions(chainId: $chainId, accountName: $accountName, first: $first, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges { node { ${Ec} } }
      }
    }
  `,{chainId:e.chainId||null,accountName:e.accountName||null,first:t,after:e.after??null})).transactions;return{items:n.edges.map(({node:e})=>Tc(e)),totalCount:n.totalCount,hasNextPage:n.pageInfo.hasNextPage,endCursor:n.pageInfo.endCursor}}async function jc(e){let t=(await xc(`
    query TxDetail($rk: String!) {
      transaction(requestKey: $rk) {
        hash
        sigs { sig }
        cmd {
          networkId
          nonce
          meta { chainId sender creationTime gasLimit gasPrice ttl }
          signers {
            pubkey
            scheme
            address
            clist { name args }
          }
          payload {
            __typename
            ... on ExecutionPayload { code data }
            ... on ContinuationPayload { data pactId step rollback proof }
          }
        }
        result {
          __typename
          ... on TransactionMempoolInfo { status }
          ... on TransactionResult {
            goodResult
            badResult
            gas
            continuation
            logs
            transactionId
            block { hash height chainId creationTime }
            events(first: 100) {
              edges {
                node {
                  qualifiedName
                  moduleName
                  name
                  parameterText
                  chainId
                  height
                  requestKey
                  orderIndex
                }
              }
            }
            transfers(first: 100) {
              edges {
                node {
                  amount
                  senderAccount
                  receiverAccount
                  moduleName
                  chainId
                  height
                  requestKey
                  creationTime
                  crossChainTransfer { chainId requestKey }
                }
              }
            }
          }
        }
      }
    }
  `,{rk:e})).transaction;if(!t)return null;let n=t.cmd.payload.__typename===`ContinuationPayload`||!!t.cmd.payload.pactId,r=`pending`;return(t.result.__typename===`TransactionResult`||t.result.block)&&(r=t.result.badResult?`failure`:`success`),{hash:t.hash,networkId:t.cmd.networkId,nonce:t.cmd.nonce,chainId:Number(t.cmd.meta.chainId),sender:t.cmd.meta.sender,creationTime:t.cmd.meta.creationTime,gasLimit:Number(t.cmd.meta.gasLimit??0),gasPrice:t.cmd.meta.gasPrice??`0`,ttl:Number(t.cmd.meta.ttl??0),kind:n?`cont`:`exec`,code:n?null:Cc(t.cmd.payload.code),data:t.cmd.payload.data??`{}`,pactId:t.cmd.payload.pactId??null,step:t.cmd.payload.step??null,rollback:t.cmd.payload.rollback??null,proof:t.cmd.payload.proof??null,signers:t.cmd.signers,sigs:t.sigs.map(e=>e.sig),status:r,goodResult:t.result.goodResult??null,badResult:t.result.badResult??null,gas:Number(t.result.gas??0),continuation:t.result.continuation??null,logs:t.result.logs??null,transactionId:t.result.transactionId==null?null:String(t.result.transactionId),block:t.result.block?{hash:t.result.block.hash,height:Number(t.result.block.height),chainId:Number(t.result.block.chainId),creationTime:t.result.block.creationTime}:null,events:(t.result.events?.edges??[]).filter(e=>e!==null).map(({node:e})=>({qualifiedName:e.qualifiedName,moduleName:e.moduleName,name:e.name,parameterText:e.parameterText,chainId:Number(e.chainId),height:Number(e.height),requestKey:e.requestKey,orderIndex:Number(e.orderIndex)})),transfers:(t.result.transfers?.edges??[]).filter(e=>e!==null).map(({node:e})=>({amount:e.amount,senderAccount:e.senderAccount,receiverAccount:e.receiverAccount,moduleName:e.moduleName,chainId:Number(e.chainId),height:Number(e.height),requestKey:e.requestKey,creationTime:e.creationTime,crossChain:e.crossChainTransfer?{chainId:Number(e.crossChainTransfer.chainId),requestKey:e.crossChainTransfer.requestKey}:null}))}}async function Mc(e){let t=(await xc(`
    query AccountDetail($account: String!) {
      fungibleAccount(accountName: $account, fungibleName: "coin") {
        accountName
        fungibleName
        totalBalance
        chainAccounts {
          chainId
          balance
          guard {
            __typename
            raw
            ... on KeysetGuard { keys predicate }
            ... on UserGuard { fun args }
          }
        }
        transactions(first: 25) {
          totalCount
          edges { node { ${Ec} } }
        }
        transfers(first: 25) {
          totalCount
          edges {
            node {
              amount
              senderAccount
              receiverAccount
              moduleName
              chainId
              height
              requestKey
              creationTime
              crossChainTransfer { chainId requestKey }
            }
          }
        }
      }
    }
  `,{account:e})).fungibleAccount;return t?{accountName:t.accountName,fungibleName:t.fungibleName,totalBalance:String(t.totalBalance),chainAccounts:t.chainAccounts.map(e=>{let t=e.guard.__typename===`KeysetGuard`?{kind:`keyset`,raw:e.guard.raw,keys:e.guard.keys??[],predicate:e.guard.predicate??``}:e.guard.__typename===`UserGuard`?{kind:`user`,raw:e.guard.raw,fun:e.guard.fun??``,args:e.guard.args??[]}:{kind:`raw`,raw:e.guard.raw};return{chainId:e.chainId,balance:e.balance,guard:t}}),transactions:t.transactions.edges.map(({node:e})=>Tc(e)),txTotal:t.transactions.totalCount,transfers:t.transfers.edges.map(({node:e})=>({amount:e.amount,senderAccount:e.senderAccount,receiverAccount:e.receiverAccount,moduleName:e.moduleName,chainId:Number(e.chainId),height:Number(e.height),requestKey:e.requestKey,creationTime:e.creationTime,crossChain:e.crossChainTransfer?{chainId:Number(e.crossChainTransfer.chainId),requestKey:e.crossChainTransfer.requestKey}:null})),transferTotal:t.transfers.totalCount}:null}async function Nc(e){let t=e.first??30,n=(await xc(`
    query EventsList($qualified: String, $module: String, $chainId: String, $first: Int, $after: String) {
      events(
        qualifiedEventName: $qualified
        moduleName: $module
        chainId: $chainId
        first: $first
        after: $after
      ) {
        totalCount
        pageInfo { hasNextPage endCursor }
        edges {
          node {
            qualifiedName
            moduleName
            name
            parameterText
            chainId
            height
            requestKey
            orderIndex
            block { hash creationTime }
          }
        }
      }
    }
  `,{qualified:e.qualifiedEventName||null,module:e.qualifiedEventName?null:e.moduleName||null,chainId:e.chainId||null,first:t,after:e.after??null})).events;return{items:n.edges.map(({node:e})=>({qualifiedName:e.qualifiedName,moduleName:e.moduleName,name:e.name,parameterText:e.parameterText,chainId:Number(e.chainId),height:Number(e.height),requestKey:e.requestKey,orderIndex:Number(e.orderIndex),blockHash:e.block.hash,creationTime:e.block.creationTime})),totalCount:n.totalCount,hasNextPage:n.pageInfo.hasNextPage,endCursor:n.pageInfo.endCursor}}async function Pc(e){try{let t=await xc(`
      query ProbeHash($h: String!) {
        tx: transaction(requestKey: $h) { hash }
        blk: block(hash: $h) { hash }
      }
    `,{h:e});return t.tx?`tx`:t.blk?`block`:null}catch{return null}}function Fc(e,t=10,n=8){return e.length<=t+n+3?e:`${e.slice(0,t)}…${e.slice(-n)}`}function X(e){let t=typeof e==`number`?e:Number(e);return Number.isFinite(t)?t.toLocaleString(`en-US`):String(e)}function Ic(e,t=6){let n=typeof e==`number`?String(e):e.trim(),r=Number(n);return Number.isFinite(r)?r.toLocaleString(`en-US`,{minimumFractionDigits:0,maximumFractionDigits:t}):n}function Lc(e,t){let n=Number(t);if(!Number.isFinite(n)||!Number.isFinite(e))return`0`;let r=e*n;return r===0?`0`:r<1e-6?r.toExponential(2):r.toFixed(8).replace(/\.?0+$/,``)}function Rc(e){let t=new Date(e);return Number.isNaN(t.getTime())?e:t.toLocaleString(`en-US`,{year:`numeric`,month:`short`,day:`numeric`,hour:`2-digit`,minute:`2-digit`,second:`2-digit`})}function zc(e){let t=Date.parse(e);if(Number.isNaN(t))return e;let n=Math.round((Date.now()-t)/1e3);if(n<0||n<5)return`just now`;if(n<60)return`${n}s ago`;let r=Math.floor(n/60);if(r<60)return`${r}m ago`;let i=Math.floor(r/60);return i<24?`${i}h ago`:`${Math.floor(i/24)}d ago`}var Bc=K(`<svg><circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/></svg>`);function Vc(e){let t=Bc();return G(t,()=>Y(e)),t}var Hc=K(`<svg><path d="M20 6 9 17l-5-5"/></svg>`);function Uc(e){let t=Hc();return G(t,()=>Y(e)),t}var Wc=K(`<svg><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>`);function Gc(e){let t=Wc();return G(t,()=>Y(e)),t}var Kc=`/explorer`;function qc(e){return e===Kc||e===`${Kc}/`?`/`:e.startsWith(`${Kc}/`)?e.slice(9):e||`/`}function Jc(e=window.location){let t=qc(e.pathname).replace(/\/+$/,``)||`/`,n=new URLSearchParams(e.search);if(t===`/`)return{kind:`overview`};if(t===`/blocks`){let e=n.get(`height`),t=e!==null&&/^\d+$/.test(e)?Number(e):null;return{kind:`blocks`,chain:n.get(`chain`)||null,height:t}}return t.startsWith(`/block/`)?{kind:`block`,hash:decodeURIComponent(t.slice(7))}:t===`/txs`||t===`/transactions`?{kind:`txs`,chain:n.get(`chain`)||null,account:n.get(`account`)||null,q:n.get(`q`)||null}:t.startsWith(`/tx/`)?{kind:`tx`,requestKey:decodeURIComponent(t.slice(4))}:t.startsWith(`/txdetail/`)?{kind:`tx`,requestKey:decodeURIComponent(t.slice(10))}:t.startsWith(`/account/`)?{kind:`account`,accountName:decodeURIComponent(t.slice(9))}:t===`/events`?{kind:`events`,name:n.get(`name`)||null,chain:n.get(`chain`)||null}:{kind:`overview`}}function Yc(e){let t=new URLSearchParams(window.location.search).get(`node`),n=e=>{let n=new URLSearchParams;t&&n.set(`node`,t);for(let[t,r]of Object.entries(e))r!=null&&String(r)!==``&&n.set(t,String(r));let r=n.toString();return r?`?${r}`:``};switch(e.kind){case`overview`:return`${Kc}/${n({})}`;case`blocks`:return`${Kc}/blocks${n({chain:e.chain,height:e.height})}`;case`block`:return`${Kc}/block/${encodeURIComponent(e.hash)}${n({})}`;case`txs`:return`${Kc}/txs${n({chain:e.chain,account:e.account,q:e.q})}`;case`tx`:return`${Kc}/tx/${encodeURIComponent(e.requestKey)}${n({})}`;case`account`:return`${Kc}/account/${encodeURIComponent(e.accountName)}${n({})}`;case`events`:return`${Kc}/events${n({name:e.name,chain:e.chain})}`}}var[Z,Xc]=L(Jc());function Q(e){let t=Yc(e);window.location.pathname+window.location.search!==t&&window.history.pushState(null,``,t),Xc(e),window.scrollTo({top:0,behavior:`instant`})}typeof window<`u`&&window.addEventListener(`popstate`,()=>{Xc(Jc())});var Zc=K(`<a></a>`),Qc=K(`<button type="button"></button>`),$c=K(`<span></span>`),el=K(`<span class="exp-inline"><!----></span>`),tl=K(`<div style="position: relative"><pre></pre></div>`),nl=K(`<div><div><div style="font-weight: 600"></div><div style="font-size: 13px; color: var(--exp-text-muted); margin-top: 2px"></div></div></div>`),rl=K(`<span class="exp-chain-pill">Ch </span>`),il=K(`<span style="color: var(--exp-text-dim)">—</span>`),al=K(`<div style="position: absolute; top: 8px; right: 8px; z-index: 2"></div>`),ol=()=>`exp-chain-pill`,sl=()=>13,cl=()=>`exp-link exp-mono`,ll=()=>`Copy request key`,ul=()=>`Copy block hash`,dl=()=>18,fl=()=>`Copy account`,pl=()=>`Copy`;xo([`click`]);function $(e){let t=Zc();return V(()=>({a:Yc(H(e.to)),b:H(e.class)??`exp-link`,c:Mi(e.title)}),(e,n={})=>{e.a!==n.a&&ko(t,`href`,e.a),e.b=Fo(t,`class`,e.b,n.b),e.c!==n.c&&ko(t,`title`,e.c)}),t.__bq_click=t=>{t.metaKey||t.ctrlKey||t.shiftKey||t.altKey||t.button!==0||(t.preventDefault(),Q(H(e.to)))},t.__bqs=j(),W(t,e.children),t}function ml(e){let[t,n]=L(!1),r,i=t=>{t.stopPropagation(),navigator.clipboard?.writeText(H(e.value)).then(()=>{n(!0),r&&clearTimeout(r),r=setTimeout(()=>n(!1),1500)})},a=Qc();return V(()=>({a:`exp-copy-btn${t()?` copied`:``}`,b:H(e.label)??`Copy to clipboard`,c:H(e.label)??`Copy to clipboard`}),(e,t={})=>{e.a=Fo(a,`class`,e.a,t.a),e.b!==t.b&&ko(a,`title`,e.b),e.c!==t.c&&ko(a,`aria-label`,e.c)}),a.__bq_click=i,a.__bqs=j(),q(a,null,()=>+!!t(),[z(()=>B(Gc,{size:sl})),z(()=>B(Uc,{size:sl}))]),a}function hl(e){let t=()=>H(e.status)===`success`?`Success`:H(e.status)===`failure`?`Failed`:`Pending`,n=$c();return V(()=>`exp-badge ${H(e.status)}`,(e,t)=>{Fo(n,`class`,e,t)}),W(n,t),n}function gl(e){return q(null,null,()=>H(e.clickable)===!1?0:1,[z(()=>{let t=rl();return W(t,e.chainId),t}),z(()=>B($,{to:()=>({kind:`blocks`,chain:String(H(e.chainId)),height:null}),class:ol,title:()=>`View blocks on chain ${H(e.chainId)}`,children:ji([`Ch `,e.chainId])}))])}function _l(e){let t=el(),n=t.firstChild;return W(t,B($,{to:()=>({kind:`tx`,requestKey:H(e.requestKey)}),class:cl,title:e.requestKey,children:()=>H(e.full)?H(e.requestKey):Fc(H(e.requestKey),10,8)}),n),W(t,B(ml,{value:e.requestKey,label:ll})),t}function vl(e){let t=el(),n=t.firstChild;return W(t,B($,{to:()=>({kind:`block`,hash:H(e.hash)}),class:cl,title:e.hash,children:()=>H(e.height)!==void 0&&H(e.height)!==null?`#${H(e.height)}`:H(e.full)?H(e.hash):Fc(H(e.hash),10,8)}),n),W(t,B(ml,{value:e.hash,label:ul})),t}function yl(e){return q(null,null,()=>+!!H(e.account),[z(()=>il()),z(()=>{let t=el(),n=t.firstChild;return W(t,B($,{to:()=>({kind:`account`,accountName:H(e.account)}),class:cl,title:e.account,children:()=>H(e.full)?H(e.account):Fc(H(e.account),12,8)}),n),W(t,B(ml,{value:e.account,label:fl})),t})])}function bl(e){let t=tl(),n=t.firstChild;return V(()=>H(e.error)?`exp-code error`:`exp-code`,(e,t)=>{Fo(n,`class`,e,t)}),q(t,n,()=>H(e.copyable)===!1?0:1,[null,z(()=>{let t=al();return W(t,B(ml,{value:e.text,label:pl})),t})]),W(n,e.text),t}function xl(e){let t=nl(),n=t.firstChild,r=n.firstChild,i=n.lastChild;return V(()=>H(e.warn)?`exp-banner warn`:`exp-banner error`,(e,n)=>{Fo(t,`class`,e,n)}),W(t,B(Vc,{size:dl,style:ji({flexShrink:0,marginTop:`1px`})}),n),W(r,e.title),W(i,e.detail),t}var Sl=K(`<svg><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/></svg>`);function Cl(e){let t=Sl();return G(t,()=>Y(e)),t}var wl=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title"><span>Account</span></h1><div class="exp-inline exp-mono" style="margin-top: 6px; color: var(--exp-text-muted); word-break: break-all"><span></span></div></div></div><!----></div>`),Tl=K(`<div class="exp-card exp-empty"></div>`),El=K(`<div class="exp-stack"><div class="exp-kpi-grid"><div class="exp-kpi"><div class="exp-kpi-label">Total Balance (coin)</div><div class="exp-kpi-value"> KDA</div><div class="exp-kpi-sub">Across <!----> </div></div><div class="exp-kpi"><div class="exp-kpi-label">Transfers</div><div class="exp-kpi-value"></div><div class="exp-kpi-sub">Incoming & outgoing coin transfers</div></div><div class="exp-kpi"><div class="exp-kpi-label">Sent Transactions</div><div class="exp-kpi-value"></div><div class="exp-kpi-sub">Submitted as gas sender</div></div></div><div class="exp-card"><div class="exp-tabs"><button type="button">Chains & Guards <span class="exp-tab-count"></span></button><button type="button">Transfers <span class="exp-tab-count"></span></button><button type="button">Transactions <span class="exp-tab-count"></span></button></div><!----><!----></div></div>`),Dl=K(`<div class="exp-empty">No chain balances indexed for this account.</div>`),Ol=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Chain</th><th>Balance</th><th>Guard</th></tr></thead><tbody></tbody></table></div>`),kl=K(`<div class="exp-empty">No transfers recorded for this account.</div>`),Al=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Request Key</th><th>Ch</th><th>From</th><th>To</th><th>Amount</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),jl=K(`<div class="exp-empty">No transactions sent by this account.</div>`),Ml=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Request Key</th><th>Ch</th><th>Status</th><th>Code</th><th>Gas</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),Nl=K(`<tr><td></td><td class="exp-mono" style="font-weight: 600"> KDA</td><td class="exp-mono" style="font-size: 12px; color: var(--exp-text-muted)"></td></tr>`),Pl=K(`<tr><td></td><td></td><td></td><td></td><td class="exp-mono" style="font-weight: 600"> KDA</td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),Fl=K(`<tr><td></td><td></td><td></td><td><span class="exp-code-preview exp-mono"></span></td><td class="exp-mono"></td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),Il=K(`<div><span class="exp-badge neutral" style="margin-right: 6px"></span></div>`),Ll=K(`<div><span class="exp-badge info" style="margin-right: 6px">user guard</span></div>`),Rl=K(`<span></span>`),zl=()=>`Failed to load account`,Bl=()=>20,Vl=()=>`Copy account name`;xo([`click`]);function Hl(e){let[t,n]=L(null),[r,i]=L(!0),[a,o]=L(null),[s,c]=L(`chains`),l=0;Ir(()=>H(e.accountName),e=>{let t=++l;i(!0),o(null),Mc(e).then(e=>{t===l&&n(e)}).catch(e=>{t===l&&o(e instanceof Error?e.message:String(e))}).finally(()=>{t===l&&i(!1)})});let u=wl(),d=u.firstChild,f=u.lastChild,p=d.firstChild,m=p.firstChild,h=p.lastChild,g=m.firstChild,_=h.firstChild;return W(m,B(Cl,{size:Bl}),g),W(_,e.accountName),W(h,B(ml,{value:e.accountName,label:Vl})),q(u,f,()=>a()===null?0:1,[null,z(()=>B(xl,{title:zl,detail:()=>a()??``}))]),q(u,null,()=>+!!t(),[z(()=>{let t=Tl();return W(t,()=>r()?`Loading account balances and history…`:`Account "${H(e.accountName)}" has no indexed coin activity yet.`),t}),z(()=>z(e=>{let t=El(),n=t.firstChild,r=t.lastChild,i=n.firstChild,a=i.nextSibling,o=n.lastChild,l=r.firstChild,u=l.nextSibling,d=r.lastChild,f=i.lastChild,p=f.previousSibling,m=a.firstChild.nextSibling,h=o.firstChild.nextSibling,g=l.firstChild,_=g.nextSibling,v=l.lastChild,y=p.firstChild,b=f.firstChild.nextSibling,x=g.lastChild,S=_.lastChild,C=v.lastChild;return V(()=>({a:`exp-tab${s()===`chains`?` active`:``}`,b:`exp-tab${s()===`transfers`?` active`:``}`,c:`exp-tab${s()===`txs`?` active`:``}`}),(e,t={})=>{e.a=Fo(g,`class`,e.a,t.a),e.b=Fo(_,`class`,e.b,t.b),e.c=Fo(v,`class`,e.c,t.c)}),g.__bq_click=()=>c(`chains`),g.__bqs=j(),_.__bq_click=()=>c(`transfers`),_.__bqs=j(),v.__bq_click=()=>c(`txs`),v.__bqs=j(),W(p,()=>Ic(e().totalBalance,6),y),W(f,()=>e().chainAccounts.length,b),W(f,()=>e().chainAccounts.length===1?`chain`:`chains`),W(m,()=>X(e().transferTotal)),W(h,()=>X(e().txTotal)),W(x,()=>e().chainAccounts.length),W(S,()=>e().transferTotal),W(C,()=>e().txTotal),q(r,u,()=>+(s()===`chains`),[null,z(()=>q(null,null,()=>+(e().chainAccounts.length>0),[z(()=>Dl()),z(()=>{let t=Ol();return J(t.firstChild.lastChild,null,()=>e().chainAccounts,null,z(e=>{let t=Nl(),n=t.firstChild,r=n.nextSibling,i=t.lastChild,a=r.firstChild;return W(n,B(gl,{chainId:()=>e.chainId})),W(r,()=>Ic(e.balance,8),a),q(i,null,()=>e.guard.kind===`keyset`?1:e.guard.kind===`user`?2:0,[z(()=>{let t=Rl();return W(t,()=>e.guard.raw||`—`),t}),z(()=>{let t=Il();return W(t.firstChild,()=>e.guard.predicate||`keys-all`),W(t,()=>(e.guard.keys??[]).map(e=>Fc(e,10,8)).join(`, `)),t}),z(()=>{let t=Ll();return W(t,()=>e.guard.fun),t})]),t})),t})]))]),q(r,d,()=>+(s()===`transfers`),[null,z(()=>q(null,null,()=>+(e().transfers.length>0),[z(()=>kl()),z(()=>{let t=Al();return J(t.firstChild.lastChild,null,()=>e().transfers,null,z(e=>{let t=Pl(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=a.nextSibling,s=t.lastChild,c=o.firstChild;return W(n,B(_l,{requestKey:()=>e.requestKey})),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B(yl,{account:()=>e.senderAccount})),W(a,B(yl,{account:()=>e.receiverAccount})),W(o,()=>Ic(e.amount,8),c),W(s,()=>zc(e.creationTime)),t})),t})]))]),q(r,null,()=>+(s()===`txs`),[null,z(()=>q(null,null,()=>+(e().transactions.length>0),[z(()=>jl()),z(()=>{let t=Ml();return J(t.firstChild.lastChild,null,()=>e().transactions,null,z(e=>{let t=Fl(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=a.nextSibling,s=t.lastChild,c=a.firstChild;return W(n,B(_l,{requestKey:()=>e.hash})),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B(hl,{status:()=>e.status})),W(c,()=>e.codePreview||`—`),W(o,()=>X(e.gas)),W(s,()=>zc(e.creationTime)),t})),t})]))]),t})(()=>t()))]),u}var Ul=K(`<svg><path d="m12 19-7-7 7-7"/><path d="M19 12H5"/></svg>`);function Wl(e){let t=Ul();return G(t,()=>Y(e)),t}var Gl=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title" style="margin-top: 6px"><span>Block </span></h1></div></div><!----></div>`),Kl=K(`<span>All Blocks</span>`),ql=K(`<div class="exp-card exp-empty"></div>`),Jl=K(`<div class="exp-stack"><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Block Header</h2><span style="font-size: 12.5px; color: var(--exp-text-muted)"> (<!---->)</span></div><div class="exp-card-body"><div class="exp-kv"><div class="exp-kv-key">Block Hash</div><div class="exp-kv-val exp-mono exp-inline"><span></span></div><div class="exp-kv-key">Height & Chain</div><div class="exp-kv-val exp-inline"><span class="exp-mono">#</span></div><div class="exp-kv-key">Parent Block</div><div class="exp-kv-val"></div><div class="exp-kv-key">Payload Hash</div><div class="exp-kv-val exp-mono exp-inline"><span></span></div><div class="exp-kv-key">PoW Hash</div><div class="exp-kv-val exp-mono"></div><div class="exp-kv-key">Difficulty / Nonce</div><div class="exp-kv-val exp-mono"> · nonce </div><div class="exp-kv-key">Total Gas Used</div><div class="exp-kv-val exp-mono"> KDA</div></div></div></div><div class="exp-card"><div class="exp-tabs"><button type="button">Transactions <span class="exp-tab-count"></span></button><button type="button">Events <span class="exp-tab-count"></span></button><button type="button">Coinbase</button></div><!----><!----></div></div>`),Yl=K(`<span style="color: var(--exp-text-dim)">Genesis block</span>`),Xl=K(`<div class="exp-kv-key">Adjacent Neighbors</div>`),Zl=K(`<div class="exp-kv-val" style="display: flex; gap: 8px; flex-wrap: wrap"></div>`),Ql=K(`<div class="exp-empty">No user transactions in this block.</div>`),$l=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Request Key</th><th>Status</th><th>Sender</th><th>Code</th><th>Gas</th></tr></thead><tbody></tbody></table></div>`),eu=K(`<div class="exp-empty">No events in this block.</div>`),tu=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Event</th><th>Parameters</th><th>Request Key</th></tr></thead><tbody></tbody></table></div>`),nu=K(`<div class="exp-card-body"></div>`),ru=K(`<tr><td></td><td></td><td></td><td><span class="exp-code-preview exp-mono"></span></td><td class="exp-mono"></td></tr>`),iu=K(`<tr><td class="exp-mono" style="font-weight: 600"></td><td class="exp-mono" style="color: var(--exp-text-muted); max-width: 480px; word-break: break-all"></td><td></td></tr>`),au=()=>`Failed to load block`,ou=()=>`exp-link exp-inline`,su=()=>`Back to blocks`,cu=()=>14,lu=()=>20,uu=()=>`Copy block hash`,du=()=>!0,fu=()=>`Copy payload hash`,pu=()=>`exp-badge neutral exp-mono`;xo([`click`]);function mu(e){let[t,n]=L(null),[r,i]=L(!0),[a,o]=L(null),[s,c]=L(`txs`),l=0;Ir(()=>H(e.hash),e=>{let t=++l;i(!0),o(null),kc(e).then(e=>{t===l&&n(e)}).catch(e=>{t===l&&o(e instanceof Error?e.message:String(e))}).finally(()=>{t===l&&i(!1)})});let u=Gl(),d=u.firstChild,f=u.lastChild,p=d.firstChild,m=p.firstChild,h=m.firstChild;return W(p,B($,{to:ji({kind:`blocks`,chain:null,height:null}),class:ou,title:su,children:z(()=>[B(Wl,{size:cu}),z(()=>Kl())])}),m),W(m,B(Zs,{size:lu}),h),W(h,()=>t()?`#${X(t().height)}`:Fc(H(e.hash),10,8)),q(m,null,()=>+!!t(),[null,z(()=>z(e=>Pn(()=>B(gl,{chainId:()=>e().chainId})))(()=>t()))]),q(u,f,()=>a()===null?0:1,[null,z(()=>B(xl,{title:au,detail:()=>a()??``}))]),q(u,null,()=>+!!t(),[z(()=>{let t=ql();return W(t,()=>r()?`Loading block details…`:`Block "${H(e.hash)}" was not found in the index.`),t}),z(()=>z(e=>{let t=Jl(),n=t.firstChild,r=t.lastChild,i=n.firstChild,a=n.lastChild,o=r.firstChild,l=o.nextSibling,u=r.lastChild,d=i.lastChild,f=a.firstChild,p=o.firstChild,m=p.nextSibling,h=o.lastChild,g=d.firstChild,_=g.nextSibling,v=f.firstChild.nextSibling,y=v.nextSibling.nextSibling,b=y.nextSibling.nextSibling,x=b.nextSibling.nextSibling,S=x.nextSibling.nextSibling,C=S.nextSibling.nextSibling,w=f.lastChild,T=p.lastChild,E=m.lastChild,D=v.firstChild,O=y.firstChild,ee=x.firstChild,k=C.firstChild,te=w.firstChild;return V(()=>({a:`exp-tab${s()===`txs`?` active`:``}`,b:`exp-tab${s()===`events`?` active`:``}`,c:`exp-tab${s()===`coinbase`?` active`:``}`}),(e,t={})=>{e.a=Fo(p,`class`,e.a,t.a),e.b=Fo(m,`class`,e.b,t.b),e.c=Fo(h,`class`,e.c,t.c)}),p.__bq_click=()=>c(`txs`),p.__bqs=j(),m.__bq_click=()=>c(`events`),m.__bqs=j(),h.__bq_click=()=>c(`coinbase`),h.__bqs=j(),W(d,()=>Rc(e().creationTime),g),W(d,()=>zc(e().creationTime),_),W(D,()=>e().hash),W(v,B(ml,{value:()=>e().hash,label:uu})),W(O,()=>X(e().height)),W(y,B(gl,{chainId:()=>e().chainId})),q(b,null,()=>+!!e().parent,[z(()=>Yl()),z(()=>z(e=>Pn(()=>B(vl,{hash:()=>e().hash,full:du})))(()=>e().parent))]),W(ee,()=>e().payloadHash),W(x,B(ml,{value:()=>e().payloadHash,label:fu})),W(S,()=>e().powHash),W(C,()=>e().difficulty,k),W(C,()=>e().nonce),W(w,()=>Ic(e().totalGasUsedInKda,8),te),q(f,null,()=>+(e().neighbors.length>0),[null,z(()=>[Xl(),(()=>{let t=Zl();return J(t,null,()=>e().neighbors,null,z(e=>Pn(()=>B($,{to:()=>({kind:`block`,hash:e.hash}),class:pu,title:()=>e.hash,children:ji([`Ch `,()=>e.chainId,`: `,()=>Fc(e.hash,6,4)])})))),t})()])]),W(T,()=>e().txTotal),W(E,()=>e().eventTotal),q(r,l,()=>+(s()===`txs`),[null,z(()=>q(null,null,()=>+(e().transactions.length>0),[z(()=>Ql()),z(()=>{let t=$l();return J(t.firstChild.lastChild,null,()=>e().transactions,null,z(e=>{let t=ru(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=t.lastChild,s=a.firstChild;return W(n,B(_l,{requestKey:()=>e.hash})),W(r,B(hl,{status:()=>e.status})),W(i,B(yl,{account:()=>e.sender})),W(s,()=>e.codePreview||`—`),W(o,()=>X(e.gas)),t})),t})]))]),q(r,u,()=>+(s()===`events`),[null,z(()=>q(null,null,()=>+(e().events.length>0),[z(()=>eu()),z(()=>{let t=tu();return J(t.firstChild.lastChild,null,()=>e().events,null,z(e=>{let t=iu(),n=t.firstChild,r=n.nextSibling,i=t.lastChild;return W(n,()=>e.qualifiedName),W(r,()=>e.parameterText),W(i,B(_l,{requestKey:()=>e.requestKey})),t})),t})]))]),q(r,null,()=>+(s()===`coinbase`),[null,z(()=>{let t=nu();return W(t,B(bl,{text:()=>wc(e().coinbase)||`(no coinbase output)`})),t})]),t})(()=>t()))]),u}var hu=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title">Blocks<!----></h1><p class="exp-subtitle"></p></div><form class="exp-filters"><select class="exp-select" aria-label="Filter by chain"><option>All chains</option></select><input class="exp-input" type="text" inputMode="numeric" placeholder="Height…" style="width: 110px"><button type="submit" class="exp-btn">Filter</button></form></div><div class="exp-card"></div></div>`),gu=K(`<span class="exp-chain-pill">Chain </span>`),_u=K(`<span class="exp-badge info">Height #</span>`),vu=K(`<option>Chain </option>`),yu=K(`<button type="button" class="exp-btn">Clear</button>`),bu=K(`<div class="exp-empty"></div>`),xu=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Height</th><th>Chain</th><th>Block Hash</th><th>Transactions</th><th>Gas Used</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),Su=K(`<div class="exp-pager"><span style="font-size: 12.5px; color: var(--exp-text-muted)">Page </span><div class="exp-inline"><button type="button" class="exp-btn">Previous</button><button type="button" class="exp-btn">Next</button></div></div>`),Cu=K(`<tr><td></td><td></td><td></td><td><span> </span></td><td class="exp-mono" style="color: var(--exp-text-muted)"> KDA</td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),wu=()=>`Failed to load blocks`,Tu=()=>20,Eu=()=>`exp-link exp-mono`,Du=()=>Q({kind:`blocks`,chain:null,height:null});xo([`click`,`input`]);function Ou(e){let[t,n]=L([]),[r,i]=L(0),[a,o]=L(!1),[s,c]=L(null),[l,u]=L([null]),[d,f]=L(0),[p,m]=L(!0),[h,g]=L(null),[_,v]=L(H(e.height)===null?``:String(H(e.height))),y=0;Ir(()=>[H(e.chain),H(e.height)],([,e])=>{v(e===null?``:String(e)),u([null]),f(0)}),Ir(()=>[H(e.chain),H(e.height),d(),H(e.tick)],([e,t,r])=>{let a=Pn(l)[r]??null,s=++y;m(!0),g(null),Oc({chainId:e,height:t,after:a,first:25}).then(e=>{s===y&&(n(e.items),i(e.totalCount),o(e.hasNextPage),c(e.endCursor))}).catch(e=>{s===y&&g(e instanceof Error?e.message:String(e))}).finally(()=>{s===y&&m(!1)})});let b=t=>{t.preventDefault();let n=_().trim(),r=n&&/^\d+$/.test(n)?Number(n):null;Q({kind:`blocks`,chain:H(e.chain),height:r})},x=hu(),S=x.firstChild,C=x.lastChild,w=S.firstChild,T=S.lastChild,E=w.firstChild,D=w.lastChild,O=T.firstChild,ee=O.nextSibling,k=E.firstChild,te=E.lastChild,A=O.firstChild;return Wo(T,`submit`,b),Wo(O,`change`,t=>{Q({kind:`blocks`,chain:t.currentTarget.value||null,height:H(e.height)})}),V(()=>_(),e=>{Po(ee,`value`,e)}),ee.__bq_input=e=>v(e.currentTarget.value),ee.__bqs=j(),No(A,`value`,``),W(E,B(Zs,{size:Tu}),k),q(E,te,()=>H(e.chain)===null?0:1,[null,z(()=>{let t=gu();return W(t,e.chain),t})]),q(E,null,()=>H(e.height)===null?0:1,[null,z(()=>{let t=_u();return W(t,e.height),t})]),W(D,()=>`${X(r())} indexed blocks`),J(O,null,()=>H(e.chains),null,z(e=>{let t=vu();return qo(t,No,`value`,e),W(t,e),t})),q(T,null,()=>+(H(e.chain)!==null||H(e.height)!==null),[null,z(()=>{let e=yu();return e.__bq_click=Du,e.__bqs=j(),e})]),q(x,C,()=>h()===null?0:1,[null,z(()=>B(xl,{title:wu,detail:()=>h()??``}))]),q(C,null,()=>+(t().length>0),[z(()=>{let e=bu();return W(e,()=>p()?`Loading blocks…`:`No matching blocks found.`),e}),z(()=>[(()=>{let e=xu();return J(e.firstChild.lastChild,null,()=>t(),null,z(e=>{let t=Cu(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=a.nextSibling,s=t.lastChild,c=a.firstChild,l=o.firstChild,u=c.firstChild;return qo(c,Fo,`class`,()=>e.txCount>0?`exp-badge info`:`exp-badge neutral`),W(n,B(vl,{hash:()=>e.hash,height:()=>e.height})),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B($,{to:()=>({kind:`block`,hash:e.hash}),class:Eu,title:()=>e.hash,children:()=>Fc(e.hash,12,10)})),W(c,()=>e.txCount,u),W(c,()=>e.txCount===1?`tx`:`txs`),W(o,()=>Ic(e.totalGasUsedInKda,6),l),W(s,()=>zc(e.creationTime)),t})),e})(),(()=>{let e=Su(),t=e.firstChild,n=e.lastChild,r=n.firstChild,i=n.lastChild;return V(()=>({a:d()===0,b:!a()||!s()}),(e,t={})=>{e.a!==t.a&&No(r,`disabled`,e.a),e.b!==t.b&&No(i,`disabled`,e.b)}),r.__bq_click=()=>f(Math.max(0,d()-1)),r.__bqs=j(),i.__bq_click=()=>{let e=s();if(!e)return;let t=l().slice(0,d()+1);t.push(e),u(t),f(d()+1)},i.__bqs=j(),W(t,()=>d()+1),e})()])]),V(()=>H(e.chain)??``,e=>{Po(O,`value`,e)}),x}var ku=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title">Events<!----></h1><p class="exp-subtitle"></p></div><form class="exp-filters"><select class="exp-select" aria-label="Filter by chain"><option>All chains</option></select><input class="exp-input" type="text" placeholder="Event (e.g. coin.TRANSFER or coin)…" style="width: 240px"><button type="submit" class="exp-btn">Filter</button></form></div><div class="exp-card"></div></div>`),Au=K(`<span class="exp-badge info exp-mono"></span>`),ju=K(`<span class="exp-chain-pill">Chain </span>`),Mu=K(`<option>Chain </option>`),Nu=K(`<button type="button" class="exp-btn">Clear</button>`),Pu=K(`<div class="exp-empty"></div>`),Fu=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Event</th><th>Ch</th><th>Block</th><th>Parameters</th><th>Request Key</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),Iu=K(`<div class="exp-pager"><span style="font-size: 12.5px; color: var(--exp-text-muted)">Page </span><div class="exp-inline"><button type="button" class="exp-btn">Previous</button><button type="button" class="exp-btn">Next</button></div></div>`),Lu=K(`<tr><td class="exp-mono" style="font-weight: 600; white-space: nowrap"></td><td></td><td></td><td class="exp-mono" style="color: var(--exp-text-muted); max-width: 420px; word-break: break-all"></td><td></td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),Ru=K(`<span class="exp-mono">#</span>`),zu=()=>`Failed to load events`,Bu=()=>20,Vu=()=>Q({kind:`events`,name:null,chain:null});xo([`click`,`input`]);function Hu(e){let[t,n]=L([]),[r,i]=L(0),[a,o]=L(!1),[s,c]=L(null),[l,u]=L([null]),[d,f]=L(0),[p,m]=L(!0),[h,g]=L(null),[_,v]=L(H(e.name)??``),y=0;Ir(()=>[H(e.name),H(e.chain)],([e])=>{v(e??``),u([null]),f(0)}),Ir(()=>[H(e.name),H(e.chain),d(),H(e.tick)],([e,t,r])=>{let a=e?.trim()||null,s=Pn(l)[r]??null,u=++y;m(!0),g(null);let d=!!(a&&/\.[A-Z_][A-Z0-9_-]*$/.test(a));Nc({qualifiedEventName:d?a:null,moduleName:d?null:a,chainId:t,after:s,first:30}).then(e=>{u===y&&(n(e.items),i(e.totalCount),o(e.hasNextPage),c(e.endCursor))}).catch(e=>{u===y&&g(e instanceof Error?e.message:String(e))}).finally(()=>{u===y&&m(!1)})});let b=t=>{t.preventDefault(),Q({kind:`events`,name:_().trim()||null,chain:H(e.chain)})},x=ku(),S=x.firstChild,C=x.lastChild,w=S.firstChild,T=S.lastChild,E=w.firstChild,D=w.lastChild,O=T.firstChild,ee=O.nextSibling,k=E.firstChild,te=E.lastChild,A=O.firstChild;return Wo(T,`submit`,b),Wo(O,`change`,t=>{let n=t.currentTarget.value||null;Q({kind:`events`,name:H(e.name),chain:n})}),V(()=>_(),e=>{Po(ee,`value`,e)}),ee.__bq_input=e=>v(e.currentTarget.value),ee.__bqs=j(),No(A,`value`,``),W(E,B(_c,{size:Bu}),k),q(E,te,()=>H(e.name)===null?0:1,[null,z(()=>{let t=Au();return W(t,e.name),t})]),q(E,null,()=>H(e.chain)===null?0:1,[null,z(()=>{let t=ju();return W(t,e.chain),t})]),W(D,()=>`${X(r())} indexed events`),J(O,null,()=>H(e.chains),null,z(e=>{let t=Mu();return qo(t,No,`value`,e),W(t,e),t})),q(T,null,()=>+(H(e.name)!==null||H(e.chain)!==null),[null,z(()=>{let e=Nu();return e.__bq_click=Vu,e.__bqs=j(),e})]),q(x,C,()=>h()===null?0:1,[null,z(()=>B(xl,{title:zu,detail:()=>h()??``}))]),q(C,null,()=>+(t().length>0),[z(()=>{let e=Pu();return W(e,()=>p()?`Loading events…`:`No matching events found.`),e}),z(()=>[(()=>{let e=Fu();return J(e.firstChild.lastChild,null,()=>t(),null,z(e=>{let t=Lu(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=a.nextSibling,s=t.lastChild;return W(n,()=>e.qualifiedName),W(r,B(gl,{chainId:()=>e.chainId})),q(i,null,()=>+!!e.blockHash,[z(()=>{let t=Ru();return W(t,()=>e.height),t}),z(()=>B(vl,{hash:()=>e.blockHash,height:()=>e.height}))]),W(a,()=>e.parameterText),W(o,B(_l,{requestKey:()=>e.requestKey})),W(s,()=>e.creationTime?zc(e.creationTime):`—`),t})),e})(),(()=>{let e=Iu(),t=e.firstChild,n=e.lastChild,r=n.firstChild,i=n.lastChild;return V(()=>({a:d()===0,b:!a()||!s()}),(e,t={})=>{e.a!==t.a&&No(r,`disabled`,e.a),e.b!==t.b&&No(i,`disabled`,e.b)}),r.__bq_click=()=>f(Math.max(0,d()-1)),r.__bqs=j(),i.__bq_click=()=>{let e=s();if(!e)return;let t=l().slice(0,d()+1);t.push(e),u(t),f(d()+1)},i.__bqs=j(),W(t,()=>d()+1),e})()])]),V(()=>H(e.chain)??``,e=>{Po(O,`value`,e)}),x}var Uu=K(`<svg><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></svg>`);function Wu(e){let t=Uu();return G(t,()=>Y(e)),t}var Gu=K(`<div class="exp-stack"></div>`),Ku=K(`<div class="exp-card exp-empty"></div>`),qu=K(`<div class="exp-kpi-grid"><div class="exp-kpi"><div class="exp-kpi-label"><span>Latest Block Height</span></div><div class="exp-kpi-value"></div><div class="exp-kpi-sub"></div></div><div class="exp-kpi"><div class="exp-kpi-label"><span>Total Transactions</span></div><div class="exp-kpi-value"></div><div class="exp-kpi-sub"></div></div><div class="exp-kpi"><div class="exp-kpi-label"><span>Active Chains</span></div><div class="exp-kpi-value"></div><div class="exp-kpi-sub">Braided Chainweb topology</div></div><div class="exp-kpi"><div class="exp-kpi-label"><span>Total Gas Paid</span></div><div class="exp-kpi-value"></div><div class="exp-kpi-sub"></div></div></div>`),Ju=K(`<div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Chainweb Chains (<!---->)</h2><span style="font-size: 12px; color: var(--exp-text-dim)">Click a chain to filter blocks</span></div><div class="exp-chain-grid"></div></div>`),Yu=K(`<div class="exp-split"><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Latest Blocks</h2></div></div><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Latest Transactions</h2></div></div></div>`),Xu=K(`<button type="button" class="exp-chain-tile"><div class="exp-chain-tile-top"><span>Chain </span><span style="color: var(--exp-accent-strong); font-family: var(--exp-mono); font-size: 11px"> tx</span></div><div class="exp-chain-tile-meta"><span> blks</span></div></button>`),Zu=K(`<span>View all</span>`),Qu=K(`<div class="exp-empty">No blocks indexed yet.</div>`),$u=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Height</th><th>Chain</th><th>Hash</th><th>Txs</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),ed=K(`<div class="exp-empty">No user transactions yet. Send a transaction to see it here.</div>`),td=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Request Key</th><th>Ch</th><th>Status</th><th>Sender</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),nd=K(`<tr><td></td><td></td><td class="exp-mono" style="color: var(--exp-text-muted)"></td><td><span></span></td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),rd=K(`<tr><td><!----></td><td></td><td></td><td></td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),id=K(`<div class="exp-code-preview exp-mono" style="font-size: 11px; display: block; margin-top: 2px"></div>`),ad=()=>15,od=()=>`exp-link exp-inline`,sd=()=>`All blocks`,cd=()=>13,ld=()=>`All transactions`,ud=()=>`exp-link exp-mono`;xo([`click`]);function dd(e){let t=()=>{let t=H(e.data)?.networkInfo;return t?Ic(t.countersOfEachChain.reduce((e,t)=>e+Number(t.totalGasUsedInKda||0),0),6):`0`},n=()=>{let t=H(e.data)?.networkInfo;return t?t.countersOfEachChain.reduce((e,t)=>e+t.blocksCount,0):0},r=()=>{let t=H(e.data)?.networkInfo;if(!t)return[];let n=new Map(t.countersOfEachChain.map(e=>[e.chainId,e]));return[...t.nodeChains].sort((e,t)=>Number(e)-Number(t)).map(e=>n.get(e)??{chainId:e,blocksCount:0,transactionCount:0,totalGasUsedInKda:`0`})},i=Gu();return q(i,null,()=>H(e.data)===null?0:1,[z(()=>{let t=Ku();return W(t,()=>H(e.loading)?`Loading chain data…`:`No data yet.`),t}),z(()=>[(()=>{let r=qu(),i=r.firstChild,a=i.nextSibling,o=a.nextSibling,s=r.lastChild,c=i.firstChild,l=c.nextSibling,u=i.lastChild,d=a.firstChild,f=d.nextSibling,p=a.lastChild,m=o.firstChild,h=m.nextSibling,g=s.firstChild,_=g.nextSibling,v=s.lastChild;return W(c,B(Zs,{size:ad})),W(l,()=>X(H(e.data)?.lastBlockHeight??0)),W(u,()=>`${X(n())} indexed blocks across all chains`),W(d,B(Ys,{size:ad})),W(f,()=>X(H(e.data)?.networkInfo.transactionCount??0)),W(p,()=>`Network: ${H(e.data)?.networkInfo.networkId??`—`}`),W(m,B(tc,{size:ad})),W(h,()=>X(H(e.data)?.networkInfo.numberOfChains??0)),W(g,B(_c,{size:ad})),W(_,()=>`${t()} KDA`),W(v,()=>`Supply: ${Ic(H(e.data)?.networkInfo.coinsInCirculation??0,2)} KDA`),r})(),(()=>{let e=Ju(),t=e.firstChild,n=e.lastChild,i=t.firstChild,a=i.firstChild,o=a.nextSibling;return W(i,B(tc,{size:ad}),a),W(i,()=>r().length,o),J(n,null,()=>r(),null,z(e=>{let t=Xu(),n=t.firstChild,r=t.lastChild,i=n.firstChild,a=n.lastChild,o=r.firstChild,s=a.firstChild,c=o.firstChild;return t.__bq_click=()=>Q({kind:`blocks`,chain:e.chainId,height:null}),t.__bqs=j(),W(i,()=>e.chainId),W(a,()=>e.transactionCount,s),W(o,()=>X(e.blocksCount),c),t})),e})(),(()=>{let t=Yu(),n=t.firstChild,r=t.lastChild,i=n.firstChild,a=r.firstChild,o=i.firstChild,s=a.firstChild,c=o.firstChild,l=s.firstChild;return W(o,B(Zs,{size:ad}),c),W(i,B($,{to:ji({kind:`blocks`,chain:null,height:null}),class:od,title:sd,children:z(()=>[Zu(),B(Wu,{size:cd})])})),q(n,null,()=>+((H(e.data)?.blocks.length??0)>0),[z(()=>Qu()),z(()=>{let t=$u();return J(t.firstChild.lastChild,null,()=>H(e.data)?.blocks??[],null,z(e=>{let t=nd(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=t.lastChild,s=a.firstChild;return qo(s,Fo,`class`,()=>e.txCount>0?`exp-badge info`:`exp-badge neutral`),W(n,B(vl,{hash:()=>e.hash,height:()=>e.height})),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B($,{to:()=>({kind:`block`,hash:e.hash}),class:ud,children:()=>Fc(e.hash,8,6)})),W(s,()=>e.txCount),W(o,()=>zc(e.creationTime)),t})),t})]),W(s,B(Ys,{size:ad}),l),W(a,B($,{to:ji({kind:`txs`,chain:null,account:null,q:null}),class:od,title:ld,children:z(()=>[Zu(),B(Wu,{size:cd})])})),q(r,null,()=>+((H(e.data)?.transactions.length??0)>0),[z(()=>ed()),z(()=>{let t=td();return J(t.firstChild.lastChild,null,()=>H(e.data)?.transactions??[],null,z(e=>{let t=rd(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=t.lastChild,s=n.firstChild;return W(n,B(_l,{requestKey:()=>e.hash}),s),q(n,null,()=>+!!e.codePreview,[null,z(()=>{let t=id();return W(t,()=>e.codePreview),t})]),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B(hl,{status:()=>e.status})),W(a,B(yl,{account:()=>e.sender})),W(o,()=>zc(e.creationTime)),t})),t})]),t})()])]),i}var fd=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title">Transactions<!----></h1><p class="exp-subtitle"></p></div><form class="exp-filters"><select class="exp-select" aria-label="Filter by chain"><option>All chains</option></select><input class="exp-input" type="text" placeholder="Sender account…" style="width: 170px"><input class="exp-input" type="text" placeholder="Search Pact code…" style="width: 180px"><button type="submit" class="exp-btn">Filter</button></form></div><div class="exp-card"></div></div>`),pd=K(`<span class="exp-chain-pill">Chain </span>`),md=K(`<span class="exp-badge info">Code: </span>`),hd=K(`<option>Chain </option>`),gd=K(`<button type="button" class="exp-btn">Clear</button>`),_d=K(`<div class="exp-empty"></div>`),vd=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Request Key</th><th>Chain</th><th>Status</th><th>Block</th><th>Sender</th><th>Pact Code</th><th>Gas / Fee</th><th>Age</th></tr></thead><tbody></tbody></table></div>`),yd=K(`<div class="exp-pager"><span style="font-size: 12.5px; color: var(--exp-text-muted)">Page </span><div class="exp-inline"><button type="button" class="exp-btn">Previous</button><button type="button" class="exp-btn">Next</button></div></div>`),bd=K(`<tr><td></td><td></td><td></td><td></td><td></td><td><span class="exp-code-preview exp-mono"></span></td><td class="exp-mono" style="white-space: nowrap"><div></div><div style="font-size: 11px; color: var(--exp-text-dim)"> KDA</div></td><td style="color: var(--exp-text-muted); white-space: nowrap"></td></tr>`),xd=K(`<span class="exp-mono">#</span>`),Sd=K(`<span style="color: var(--exp-text-dim)">—</span>`),Cd=()=>`Failed to load transactions`,wd=()=>20,Td=()=>Q({kind:`txs`,chain:null,account:null,q:null});xo([`click`,`input`]);function Ed(e){let[t,n]=L([]),[r,i]=L(0),[a,o]=L(!1),[s,c]=L(null),[l,u]=L([null]),[d,f]=L(0),[p,m]=L(!0),[h,g]=L(null),[_,v]=L(H(e.q)??``),[y,b]=L(H(e.account)??``),x=0;Ir(()=>[H(e.chain),H(e.account),H(e.q)],([,e,t])=>{v(t??``),b(e??``),u([null]),f(0)}),Ir(()=>[H(e.chain),H(e.account),H(e.q),d(),H(e.tick)],([e,t,r,a])=>{let s=Pn(l)[a]??null,u=++x;m(!0),g(null),Ac({chainId:e,accountName:t,codeSearch:r,after:s,first:25}).then(e=>{u===x&&(n(e.items),i(e.totalCount),o(e.hasNextPage),c(e.endCursor))}).catch(e=>{u===x&&g(e instanceof Error?e.message:String(e))}).finally(()=>{u===x&&m(!1)})});let S=t=>{t.preventDefault(),Q({kind:`txs`,chain:H(e.chain),account:y().trim()||null,q:_().trim()||null})},C=fd(),w=C.firstChild,T=C.lastChild,E=w.firstChild,D=w.lastChild,O=E.firstChild,ee=E.lastChild,k=D.firstChild,te=k.nextSibling,A=te.nextSibling,ne=O.firstChild,re=O.lastChild,ie=k.firstChild;return Wo(D,`submit`,S),Wo(k,`change`,t=>{Q({kind:`txs`,chain:t.currentTarget.value||null,account:H(e.account),q:H(e.q)})}),V(()=>({a:y(),b:_()}),e=>{Po(te,`value`,e.a),Po(A,`value`,e.b)}),te.__bq_input=e=>b(e.currentTarget.value),te.__bqs=j(),A.__bq_input=e=>v(e.currentTarget.value),A.__bqs=j(),No(ie,`value`,``),W(O,B(Ys,{size:wd}),ne),q(O,re,()=>H(e.chain)===null?0:1,[null,z(()=>{let t=pd();return W(t,e.chain),t})]),q(O,null,()=>H(e.q)===null?0:1,[null,z(()=>{let t=md();return W(t,e.q),t})]),W(ee,()=>H(e.q)?`${X(t().length)} matching transactions`:`${X(r())} indexed transactions`),J(k,null,()=>H(e.chains),null,z(e=>{let t=hd();return qo(t,No,`value`,e),W(t,e),t})),q(D,null,()=>+(H(e.chain)!==null||H(e.account)!==null||H(e.q)!==null),[null,z(()=>{let e=gd();return e.__bq_click=Td,e.__bqs=j(),e})]),q(C,T,()=>h()===null?0:1,[null,z(()=>B(xl,{title:Cd,detail:()=>h()??``}))]),q(T,null,()=>+(t().length>0),[z(()=>{let e=_d();return W(e,()=>p()?`Loading transactions…`:`No matching transactions found.`),e}),z(()=>[(()=>{let e=vd();return J(e.firstChild.lastChild,null,()=>t(),null,z(e=>{let t=bd(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=a.nextSibling,s=o.nextSibling,c=s.nextSibling,l=t.lastChild,u=s.firstChild,d=c.firstChild,f=c.lastChild,p=f.firstChild;return qo(u,ko,`title`,()=>e.codePreview),W(n,B(_l,{requestKey:()=>e.hash})),W(r,B(gl,{chainId:()=>e.chainId})),W(i,B(hl,{status:()=>e.status})),q(a,null,()=>e.blockHash?1:e.blockHeight===null?0:2,[z(()=>Sd()),z(()=>B(vl,{hash:()=>e.blockHash,height:()=>e.blockHeight})),z(()=>{let t=xd();return W(t,()=>e.blockHeight),t})]),W(o,B(yl,{account:()=>e.sender})),W(u,()=>e.codePreview||`—`),W(d,()=>X(e.gas)),W(f,()=>Lc(e.gas,e.gasPrice),p),W(l,()=>zc(e.creationTime)),t})),e})(),(()=>{let e=yd(),t=e.firstChild,n=e.lastChild,r=n.firstChild,i=n.lastChild;return V(()=>({a:d()===0,b:!a()||!s()}),(e,t={})=>{e.a!==t.a&&No(r,`disabled`,e.a),e.b!==t.b&&No(i,`disabled`,e.b)}),r.__bq_click=()=>f(Math.max(0,d()-1)),r.__bqs=j(),i.__bq_click=()=>{let e=s();if(!e)return;let t=l().slice(0,d()+1);t.push(e),u(t),f(d()+1)},i.__bqs=j(),W(t,()=>d()+1),e})()])]),V(()=>H(e.chain)??``,e=>{Po(k,`value`,e)}),C}var Dd=K(`<svg><path d="m2 21 9.6-9.6"/><path d="m7.5 15.5 2.3 2.3a1 1 0 0 1 0 1.4l-2.1 2.1a1 1 0 0 1-1.4 0L4 19"/><circle cx="15.5" cy="7.5" r="5.5"/></svg>`);function Od(e){let t=Dd();return G(t,()=>Y(e)),t}var kd=K(`<div class="exp-stack"><div class="exp-page-head"><div><h1 class="exp-title" style="margin-top: 6px"><span>Transaction</span></h1></div></div><!----></div>`),Ad=K(`<span>All Transactions</span>`),jd=K(`<span class="exp-badge neutral"></span>`),Md=K(`<div class="exp-card exp-empty"></div>`),Nd=K(`<div class="exp-stack"><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Overview</h2><span style="font-size: 12.5px; color: var(--exp-text-muted)"> (<!---->)</span></div><div class="exp-card-body"><div class="exp-kv"><div class="exp-kv-key">Request Key</div><div class="exp-kv-val exp-mono exp-inline"><span></span></div><div class="exp-kv-key">Status</div><div class="exp-kv-val"></div><div class="exp-kv-key">Block</div><div class="exp-kv-val"></div><div class="exp-kv-key">Chain & Network</div><div class="exp-kv-val exp-inline"><span class="exp-badge neutral"></span></div><div class="exp-kv-key">Sender (Gas Payer)</div><div class="exp-kv-val"></div><div class="exp-kv-key">Gas & Transaction Fee</div><div class="exp-kv-val exp-mono"> / <!----> gas · price <!----> KDA · <strong> KDA</strong></div><div class="exp-kv-key">Nonce / TTL</div><div class="exp-kv-val exp-mono"> · TTL <!---->s</div></div></div></div><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Result</h2></div><div class="exp-card-body exp-stack"><!----><!----><!----></div></div><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title"></h2></div><div class="exp-card-body exp-stack"><!----><div><div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">Env Data</div></div></div></div><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Events (<!---->)</h2></div></div><div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Signers & Capabilities (<!---->)</h2></div></div></div>`),Pd=K(`<span style="color: var(--exp-text-dim)">Pending in mempool</span>`),Fd=K(`<span class="exp-inline"><span class="exp-mono" style="color: var(--exp-text-dim)">(<!---->)</span></span>`),Id=K(`<div style="color: var(--exp-text-muted)">Transaction is pending execution.</div>`),Ld=K(`<div><div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">Continuation State</div></div>`),Rd=K(`<div><div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">Code</div></div>`),zd=K(`<div class="exp-kv"><div class="exp-kv-key">Pact ID</div><div class="exp-kv-val exp-mono"></div><div class="exp-kv-key">Step</div><div class="exp-kv-val exp-mono"></div><div class="exp-kv-key">Rollback</div><div class="exp-kv-val exp-mono"></div></div>`),Bd=K(`<div class="exp-card"><div class="exp-card-head"><h2 class="exp-card-title">Transfers (<!---->)</h2></div><div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>Module</th><th>From</th><th>To</th><th>Amount</th><th>Cross-Chain</th></tr></thead><tbody></tbody></table></div></div>`),Vd=K(`<div class="exp-empty">No events emitted by this transaction.</div>`),Hd=K(`<div class="exp-table-wrap"><table class="exp-table"><thead><tr><th>#</th><th>Event</th><th>Parameters</th></tr></thead><tbody></tbody></table></div>`),Ud=K(`<div class="exp-empty">No signers attached.</div>`),Wd=K(`<div class="exp-card-body exp-stack"></div>`),Gd=K(`<div class="exp-kv-key">SPV Proof</div>`),Kd=K(`<div class="exp-kv-val exp-mono"></div>`),qd=K(`<tr><td class="exp-mono"></td><td></td><td></td><td class="exp-mono" style="font-weight: 600"> </td><td></td></tr>`),Jd=K(`<tr><td class="exp-mono" style="color: var(--exp-text-dim)"></td><td class="exp-mono" style="font-weight: 600; white-space: nowrap"></td><td class="exp-mono" style="color: var(--exp-text-muted); word-break: break-all"></td></tr>`),Yd=K(`<div style="padding: 12px 14px; border: 1px solid var(--exp-border); border-radius: 8px; background: var(--exp-surface-2)"><div style="display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap"><span class="exp-inline exp-mono"><span></span></span><span class="exp-badge neutral"></span></div><!----></div>`),Xd=K(`<span style="color: var(--exp-text-dim)">—</span>`),Zd=K(`<span class="exp-inline"><!----></span>`),Qd=K(`<div style="margin-top: 6px; font-size: 12px; color: var(--exp-text-dim)">Unscoped signer (no capability list)</div>`),$d=K(`<div style="margin-top: 10px; display: flex; flex-direction: column; gap: 6px"></div>`),ef=K(`<div style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--exp-border); font-size: 11.5px; color: var(--exp-text-dim)"><span style="font-weight: 600; margin-right: 6px">Sig:</span><span class="exp-mono"></span></div>`),tf=K(`<div class="exp-mono" style="font-size: 12px; color: var(--exp-text-muted)"><span style="color: var(--exp-accent-strong); font-weight: 600"></span> <span></span></div>`),nf=()=>`Failed to load transaction`,rf=()=>`exp-link exp-inline`,af=()=>`All transactions`,of=()=>14,sf=()=>20,cf=()=>!0,lf=()=>15,uf=()=>`Copy request key`,df=()=>`exp-link exp-mono`,ff=()=>13,pf=()=>`Copy public key`,mf=()=>!1,hf=()=>`Copy signature`;function gf(e){let[t,n]=L(null),[r,i]=L(!0),[a,o]=L(null),s=0;Ir(()=>H(e.requestKey),e=>{let t=++s;i(!0),o(null),jc(e).then(e=>{t===s&&n(e)}).catch(e=>{t===s&&o(e instanceof Error?e.message:String(e))}).finally(()=>{t===s&&i(!1)})});let c=kd(),l=c.firstChild,u=c.lastChild,d=l.firstChild,f=d.firstChild,p=f.firstChild;return W(d,B($,{to:ji({kind:`txs`,chain:null,account:null,q:null}),class:rf,title:af,children:z(()=>[B(Wl,{size:of}),z(()=>Ad())])}),f),W(f,B(Ys,{size:sf}),p),q(f,null,()=>+!!t(),[null,z(()=>z(e=>[Pn(()=>B(hl,{status:()=>e().status})),z(()=>Pn(()=>B(gl,{chainId:()=>e().chainId}))),z(()=>{let t=jd();return W(t,()=>e().kind===`cont`?`Continuation`:`Execution`),t})])(()=>t()))]),q(c,u,()=>a()===null?0:1,[null,z(()=>B(xl,{title:nf,detail:()=>a()??``}))]),q(c,null,()=>+!!t(),[z(()=>{let t=Md();return W(t,()=>r()?`Loading transaction details…`:`Transaction "${H(e.requestKey)}" was not found in the index.`),t}),z(()=>z(e=>{let t=Nd(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=t.lastChild,s=n.firstChild,c=n.lastChild,l=r.firstChild,u=r.lastChild,d=i.firstChild,f=i.lastChild,p=a.firstChild,m=o.firstChild,h=s.lastChild,g=c.firstChild,_=u.firstChild,v=_.nextSibling,y=u.lastChild,b=d.firstChild,x=f.firstChild,S=f.lastChild,C=p.firstChild,w=m.firstChild,T=h.firstChild,E=T.nextSibling,D=g.firstChild.nextSibling,O=D.nextSibling.nextSibling,ee=O.nextSibling.nextSibling,k=ee.nextSibling.nextSibling,te=k.nextSibling.nextSibling,A=te.nextSibling.nextSibling,ne=g.lastChild,re=C.firstChild.nextSibling,j=w.firstChild,ie=j.nextSibling,ae=D.firstChild,oe=k.firstChild,M=A.firstChild,se=M.nextSibling,ce=se.nextSibling.nextSibling,le=A.lastChild,ue=ne.firstChild,de=ue.nextSibling,fe=le.firstChild;return W(h,()=>Rc(e().block?.creationTime??e().creationTime),T),W(h,()=>zc(e().block?.creationTime??e().creationTime),E),W(ae,()=>e().hash),W(D,B(ml,{value:()=>e().hash,label:uf})),W(O,B(hl,{status:()=>e().status})),q(ee,null,()=>+!!e().block,[z(()=>Pd()),z(()=>z(e=>{let t=Fd(),n=t.firstChild,r=n.firstChild.nextSibling;return W(t,B(vl,{hash:()=>e().hash,height:()=>e().height}),n),W(n,()=>Fc(e().hash,10,8),r),t})(()=>e().block))]),W(k,B(gl,{chainId:()=>e().chainId}),oe),W(oe,()=>e().networkId||`development`),W(te,B(yl,{account:()=>e().sender,full:cf})),W(A,()=>X(e().gas),M),W(A,()=>X(e().gasLimit),se),W(A,()=>e().gasPrice,ce),W(le,()=>Lc(e().gas,e().gasPrice),fe),W(ne,()=>e().nonce||`—`,ue),W(ne,()=>X(e().ttl),de),W(ne,()=>e().transactionId?` · TxId ${e().transactionId}`:``),W(l,B(hl,{status:()=>e().status})),q(u,_,()=>e().goodResult===null?0:1,[null,z(()=>B(bl,{text:()=>wc(e().goodResult)}))]),q(u,v,()=>e().badResult===null?0:1,[null,z(()=>B(bl,{text:()=>wc(e().badResult),error:cf}))]),q(u,y,()=>+(e().goodResult===null&&e().badResult===null),[null,z(()=>Id())],2),q(u,null,()=>e().continuation===null?0:1,[null,z(()=>{let t=Ld();return W(t,B(bl,{text:()=>wc(e().continuation)})),t})]),W(b,()=>e().kind===`cont`?`Continuation Payload`:`Pact Code & Data`),q(f,x,()=>+(e().kind===`exec`),[null,z(()=>{let t=Rd();return W(t,B(bl,{text:()=>e().code||`(empty)`})),t})]),q(f,S,()=>+(e().kind===`cont`),[null,z(()=>{let t=zd(),n=t.firstChild.nextSibling,r=n.nextSibling.nextSibling,i=t.lastChild;return W(n,()=>e().pactId??`—`),W(r,()=>e().step??0),W(i,()=>String(!!e().rollback)),q(t,null,()=>+!!e().proof,[null,z(()=>[Gd(),(()=>{let t=Kd();return W(t,()=>Fc(e().proof??``,24,16)),t})()])]),t})]),W(S,B(bl,{text:()=>wc(e().data)||`{}`})),q(t,a,()=>+(e().transfers.length>0),[null,z(()=>{let t=Bd(),n=t.firstChild,r=t.lastChild,i=n.firstChild,a=r.firstChild,o=i.firstChild.nextSibling,s=a.lastChild;return W(i,()=>e().transfers.length,o),J(s,null,()=>e().transfers,null,z(e=>{let t=qd(),n=t.firstChild,r=n.nextSibling,i=r.nextSibling,a=i.nextSibling,o=t.lastChild,s=a.firstChild;return W(n,()=>e.moduleName),W(r,B(yl,{account:()=>e.senderAccount})),W(i,B(yl,{account:()=>e.receiverAccount})),W(a,()=>Ic(e.amount,8),s),W(a,()=>e.moduleName===`coin`?`KDA`:``),q(o,null,()=>+!!e.crossChain,[z(()=>Xd()),z(()=>z(e=>{let t=Zd(),n=t.firstChild;return W(t,B(gl,{chainId:()=>e().chainId,clickable:mf}),n),W(t,B(_l,{requestKey:()=>e().requestKey})),t})(()=>e.crossChain))]),t})),t})]),W(C,()=>e().events.length,re),q(a,null,()=>+(e().events.length>0),[z(()=>Vd()),z(()=>{let t=Hd();return J(t.firstChild.lastChild,null,()=>e().events,null,z(e=>{let t=Jd(),n=t.firstChild,r=n.nextSibling,i=t.lastChild;return W(n,()=>e.orderIndex),W(r,B($,{to:()=>({kind:`events`,name:e.qualifiedName,chain:null}),class:df,children:()=>e.qualifiedName})),W(i,()=>e.parameterText),t})),t})]),W(w,B(Cl,{size:lf}),j),W(w,()=>e().signers.length,ie),q(o,null,()=>+(e().signers.length>0),[z(()=>Ud()),z(()=>{let t=Wd();return J(t,null,()=>e().signers,null,z((t,n)=>{let r=Yd(),i=r.firstChild,a=r.lastChild,o=i.firstChild,s=i.lastChild,c=o.firstChild;return W(o,B(Od,{size:ff}),c),W(c,()=>t.pubkey),W(o,B(ml,{value:()=>t.pubkey,label:pf})),W(s,()=>t.scheme||`ED25519`),q(r,a,()=>+(t.clist.length>0),[z(()=>Qd()),z(()=>{let e=$d();return J(e,null,()=>t.clist,null,z(e=>{let t=tf(),n=t.firstChild,r=t.lastChild;return W(n,()=>e.name),W(r,()=>e.args),t})),e})]),q(r,null,()=>+!!e().sigs[n()],[null,z(()=>{let t=ef();return W(t.lastChild,()=>Fc(e().sigs[n()]??``,18,14)),W(t,B(ml,{value:()=>e().sigs[n()]??``,label:hf})),t})]),r})),t})]),t})(()=>t()))]),c}var _f=K(`<div class="exp-shell"><header class="exp-header"><div class="exp-header-inner"><span class="exp-net-pill" title="Connected Kadena network"><span class="exp-pulse"></span><span></span></span><form class="exp-search-form"><span class="exp-search-icon"></span><input type="search" class="exp-search-input" placeholder="Search request key, block hash, height, account (k:…), or Pact code…"><span class="exp-search-kbd">⌘K</span></form><nav class="exp-nav" aria-label="Primary"><!----><!----><!----></nav><div class="exp-header-actions"><button type="button"><span></span></button><button type="button" class="exp-icon-btn" title="Refresh now" aria-label="Refresh"></button><a target="_blank" rel="noopener noreferrer" class="exp-icon-btn" title="Open GraphiQL Explorer"><span>GraphQL</span></a><button type="button" class="exp-icon-btn" title="Toggle light/dark theme" aria-label="Toggle theme"></button></div></div></header><main class="exp-main"><!----><!----></main><footer class="exp-footer"><div class="exp-footer-inner"><span>Kadena Chainweb Devnet Explorer · Built with Barq & Arc</span><span class="exp-mono">eckoWALLET Block Explorer URL: <!---->/explorer</span></div></footer></div>`),vf=K(`<span class="exp-brand-mark">K</span>`),yf=K(`<span>Chainweb Explorer</span>`),bf=K(`<span>· <!---->ch</span>`),xf=()=>!0,Sf=()=>`Indexer is disabled on this node`,Cf=()=>`Connection error`,wf=()=>`exp-brand`,Tf=()=>14,Ef=()=>15,Df=()=>13,Of=()=>11;xo([`click`,`input`]);var kf=`pact-explorer:theme`;function Af(){try{let e=window.localStorage.getItem(kf);if(e===`light`||e===`dark`)return e}catch{}return`dark`}function jf(){let[e,t]=L(Af()),[n,r]=L(null),[i,a]=L(!0),[o,s]=L(null),[c,l]=L(!1),[u,d]=L(null),[f,p]=L(!0),[m,h]=L(0),[g,_]=L(``),[v,y]=L(!1),b;Ir(()=>e(),e=>{document.documentElement.setAttribute(`data-theme`,e);try{window.localStorage.setItem(kf,e)}catch{}});let x=e=>{(e.metaKey||e.ctrlKey)&&e.key.toLowerCase()===`k`?(e.preventDefault(),b?.focus(),b?.select()):e.key===`/`&&document.activeElement?.tagName!==`INPUT`&&document.activeElement?.tagName!==`TEXTAREA`&&document.activeElement?.tagName!==`SELECT`&&(e.preventDefault(),b?.focus())};window.addEventListener(`keydown`,x),fr(()=>window.removeEventListener(`keydown`,x));let S=0,C=()=>{let e=++S;Dc().then(t=>{e===S&&(r(t),l(!1),s(null))}).catch(t=>{e===S&&(t instanceof vc?(l(!0),s(null),Sc().then(t=>{e===S&&d(t)})):s(t instanceof Error?t.message:String(t)))}).finally(()=>{e===S&&a(!1)})};Ir(()=>m(),()=>{C()}),Ir(()=>f(),e=>{if(!e)return;let t=setInterval(()=>{document.visibilityState===`visible`&&h(e=>e+1)},3e3);return()=>clearInterval(t)});let w=async e=>{e.preventDefault();let t=g().trim();if(t&&!v()){y(!0);try{if(/^\d+$/.test(t)){Q({kind:`blocks`,chain:null,height:Number(t)});return}if(/^([kwrctu]:|sender0\d$|coin-faucet$)/i.test(t)){Q({kind:`account`,accountName:t});return}if(/^[A-Za-z0-9_-]{42,44}$/.test(t)){await Pc(t)===`block`?Q({kind:`block`,hash:t}):Q({kind:`tx`,requestKey:t});return}if(/^[a-z0-9_.-]+\.[A-Z_][A-Z0-9_-]*$/.test(t)){Q({kind:`events`,name:t,chain:null});return}Q({kind:`txs`,chain:null,account:null,q:t})}finally{y(!1)}}},T=()=>{let e=n()?.networkInfo;return e?[...e.nodeChains].sort((e,t)=>Number(e)-Number(t)):u()?.chains??[]},E=()=>n()?.networkInfo.networkId??u()?.networkId??`development`,D=()=>`${bc()}/graphql`,O=_f(),ee=O.firstChild,k=ee.nextSibling,te=O.lastChild,A=ee.firstChild,ne=k.firstChild,re=k.lastChild,ie=te.firstChild,ae=A.firstChild,oe=ae.nextSibling,M=oe.nextSibling,se=A.lastChild,ce=ie.lastChild,le=ae.lastChild,ue=oe.firstChild,de=ue.nextSibling,fe=M.firstChild,pe=fe.nextSibling,me=M.lastChild,he=se.firstChild,ge=he.nextSibling,_e=ge.nextSibling,ve=se.lastChild,ye=ce.firstChild.nextSibling,be=he.firstChild,xe=_e.firstChild;return Wo(oe,`submit`,e=>void w(e)),Uo(de,e=>{b=e}),V(()=>({a:g(),b:`exp-icon-btn${f()?` live`:``}`,c:f()?`Pause live auto-refresh`:`Resume live auto-refresh (3s)`,d:Jo(D(),`href`)}),(e,t={})=>{Po(de,`value`,e.a),e.b=Fo(he,`class`,e.b,t.b),e.c!==t.c&&ko(he,`title`,e.c),e.d!==t.d&&ko(_e,`href`,e.d)}),de.__bq_input=e=>_(e.currentTarget.value),de.__bqs=j(),he.__bq_click=()=>p(!f()),he.__bqs=j(),ge.__bq_click=()=>h(e=>e+1),ge.__bqs=j(),ve.__bq_click=()=>t(e()===`dark`?`light`:`dark`),ve.__bqs=j(),W(A,B($,{to:ji({kind:`overview`}),class:wf,children:z(()=>[vf(),yf()])}),ae),W(le,E),q(ae,null,()=>+(T().length>0),[null,z(()=>{let e=bf();return W(e,()=>T().length,e.firstChild.nextSibling),e})]),W(ue,B(dc,{size:Ef})),W(M,B($,{to:ji({kind:`overview`}),class:()=>Z().kind===`overview`?`exp-nav-link active`:`exp-nav-link`,children:z(()=>[B(tc,{size:Tf}),`Overview`])}),fe),W(M,B($,{to:ji({kind:`blocks`,chain:null,height:null}),class:()=>Z().kind===`blocks`||Z().kind===`block`?`exp-nav-link active`:`exp-nav-link`,children:z(()=>[B(Zs,{size:Tf}),`Blocks`])}),pe),W(M,B($,{to:ji({kind:`txs`,chain:null,account:null,q:null}),class:()=>Z().kind===`txs`||Z().kind===`tx`?`exp-nav-link active`:`exp-nav-link`,children:z(()=>[B(Ys,{size:Tf}),`Txs`])}),me),W(M,B($,{to:ji({kind:`events`,name:null,chain:null}),class:()=>Z().kind===`events`?`exp-nav-link active`:`exp-nav-link`,children:z(()=>[B(_c,{size:Tf}),`Events`])})),q(he,be,()=>+!!f(),[z(()=>B(sc,{size:Df})),z(()=>B(ac,{size:Df}))]),W(be,()=>f()?`Live`:`Paused`),W(ge,B(lc,{size:Tf})),W(_e,B(hc,{size:Tf}),xe),W(_e,B($s,{size:Of})),q(ve,null,()=>+(e()===`dark`),[z(()=>B(rc,{size:Tf})),z(()=>B(pc,{size:Tf}))]),q(k,ne,()=>+!!c(),[null,z(()=>B(xl,{warn:xf,title:Sf,detail:()=>u()?`Connected to ${u().networkId} (${u().chains.length} chains, cut height ${u().height??`—`}), but the GraphQL indexer is not mounted. Start the devnet with \`pact devnet start\` or \`pact server --indexer <db>\` to enable block, transaction, account, and event indexing.`:"Start the node with `--indexer <db>` (enabled by default in `pact devnet start`) to query blocks, transactions, accounts, and events."}))]),q(k,re,()=>+(!c()&&o()!==null),[null,z(()=>B(xl,{title:Cf,detail:()=>o()??``}))]),q(k,null,()=>+!c(),[null,z(()=>q(null,null,()=>Z().kind===`overview`?1:Z().kind===`blocks`?2:Z().kind===`block`?3:Z().kind===`txs`?4:Z().kind===`tx`?5:Z().kind===`account`?6:Z().kind===`events`?7:0,[null,z(()=>B(dd,{data:n,loading:i})),z(()=>B(Ou,{chain:()=>(()=>{let e=Z();return e.kind===`blocks`?e.chain:null})(),height:()=>(()=>{let e=Z();return e.kind===`blocks`?e.height:null})(),chains:T,tick:m})),z(()=>B(mu,{hash:()=>(()=>{let e=Z();return e.kind===`block`?e.hash:``})()})),z(()=>B(Ed,{chain:()=>(()=>{let e=Z();return e.kind===`txs`?e.chain:null})(),account:()=>(()=>{let e=Z();return e.kind===`txs`?e.account:null})(),q:()=>(()=>{let e=Z();return e.kind===`txs`?e.q:null})(),chains:T,tick:m})),z(()=>B(gf,{requestKey:()=>(()=>{let e=Z();return e.kind===`tx`?e.requestKey:``})()})),z(()=>B(Hl,{accountName:()=>(()=>{let e=Z();return e.kind===`account`?e.accountName:``})()})),z(()=>B(Hu,{name:()=>(()=>{let e=Z();return e.kind===`events`?e.name:null})(),chain:()=>(()=>{let e=Z();return e.kind===`events`?e.chain:null})(),chains:T,tick:m}))]))]),W(ce,window.location.origin,ye),O}var Mf=[{name:`neutral`,title:`Neutral`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.145 0 0)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.145 0 0)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.145 0 0)`,primary:`oklch(0.205 0 0)`,"primary-foreground":`oklch(0.985 0 0)`,secondary:`oklch(0.97 0 0)`,"secondary-foreground":`oklch(0.205 0 0)`,muted:`oklch(0.97 0 0)`,"muted-foreground":`oklch(0.556 0 0)`,accent:`oklch(0.97 0 0)`,"accent-foreground":`oklch(0.205 0 0)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.922 0 0)`,input:`oklch(0.922 0 0)`,ring:`oklch(0.708 0 0)`,"chart-1":`oklch(0.269 0 0)`,"chart-2":`oklch(0.371 0 0)`,"chart-3":`oklch(0.439 0 0)`,"chart-4":`oklch(0.556 0 0)`,"chart-5":`oklch(0.65 0 0)`,radius:`0.625rem`,sidebar:`oklch(0.985 0 0)`,"sidebar-foreground":`oklch(0.145 0 0)`,"sidebar-primary":`oklch(0.205 0 0)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.97 0 0)`,"sidebar-accent-foreground":`oklch(0.205 0 0)`,"sidebar-border":`oklch(0.922 0 0)`,"sidebar-ring":`oklch(0.708 0 0)`},dark:{background:`oklch(0.145 0 0)`,foreground:`oklch(0.985 0 0)`,card:`oklch(0.205 0 0)`,"card-foreground":`oklch(0.985 0 0)`,popover:`oklch(0.205 0 0)`,"popover-foreground":`oklch(0.985 0 0)`,primary:`oklch(0.922 0 0)`,"primary-foreground":`oklch(0.205 0 0)`,secondary:`oklch(0.269 0 0)`,"secondary-foreground":`oklch(0.985 0 0)`,muted:`oklch(0.269 0 0)`,"muted-foreground":`oklch(0.708 0 0)`,accent:`oklch(0.269 0 0)`,"accent-foreground":`oklch(0.985 0 0)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.556 0 0)`,"chart-1":`oklch(0.8 0 0)`,"chart-2":`oklch(0.72 0 0)`,"chart-3":`oklch(0.65 0 0)`,"chart-4":`oklch(0.58 0 0)`,"chart-5":`oklch(0.52 0 0)`,sidebar:`oklch(0.205 0 0)`,"sidebar-foreground":`oklch(0.985 0 0)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.269 0 0)`,"sidebar-accent-foreground":`oklch(0.985 0 0)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.556 0 0)`}},{name:`stone`,title:`Stone`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.147 0.004 49.25)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.147 0.004 49.25)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.147 0.004 49.25)`,primary:`oklch(0.216 0.006 56.043)`,"primary-foreground":`oklch(0.985 0.001 106.423)`,secondary:`oklch(0.97 0.001 106.424)`,"secondary-foreground":`oklch(0.216 0.006 56.043)`,muted:`oklch(0.97 0.001 106.424)`,"muted-foreground":`oklch(0.553 0.013 58.071)`,accent:`oklch(0.97 0.001 106.424)`,"accent-foreground":`oklch(0.216 0.006 56.043)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.923 0.003 48.717)`,input:`oklch(0.923 0.003 48.717)`,ring:`oklch(0.709 0.01 56.259)`,"chart-1":`oklch(0.268 0.007 34.298)`,"chart-2":`oklch(0.374 0.01 67.558)`,"chart-3":`oklch(0.444 0.011 73.639)`,"chart-4":`oklch(0.553 0.013 58.071)`,"chart-5":`oklch(0.65 0.005 56.366)`,radius:`0.625rem`,sidebar:`oklch(0.985 0.001 106.423)`,"sidebar-foreground":`oklch(0.147 0.004 49.25)`,"sidebar-primary":`oklch(0.216 0.006 56.043)`,"sidebar-primary-foreground":`oklch(0.985 0.001 106.423)`,"sidebar-accent":`oklch(0.97 0.001 106.424)`,"sidebar-accent-foreground":`oklch(0.216 0.006 56.043)`,"sidebar-border":`oklch(0.923 0.003 48.717)`,"sidebar-ring":`oklch(0.709 0.01 56.259)`},dark:{background:`oklch(0.147 0.004 49.25)`,foreground:`oklch(0.985 0.001 106.423)`,card:`oklch(0.216 0.006 56.043)`,"card-foreground":`oklch(0.985 0.001 106.423)`,popover:`oklch(0.216 0.006 56.043)`,"popover-foreground":`oklch(0.985 0.001 106.423)`,primary:`oklch(0.923 0.003 48.717)`,"primary-foreground":`oklch(0.216 0.006 56.043)`,secondary:`oklch(0.268 0.007 34.298)`,"secondary-foreground":`oklch(0.985 0.001 106.423)`,muted:`oklch(0.268 0.007 34.298)`,"muted-foreground":`oklch(0.709 0.01 56.259)`,accent:`oklch(0.268 0.007 34.298)`,"accent-foreground":`oklch(0.985 0.001 106.423)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.553 0.013 58.071)`,"chart-1":`oklch(0.8 0.005 56.366)`,"chart-2":`oklch(0.72 0.013 58.071)`,"chart-3":`oklch(0.65 0.011 73.639)`,"chart-4":`oklch(0.58 0.01 67.558)`,"chart-5":`oklch(0.52 0.007 34.298)`,sidebar:`oklch(0.216 0.006 56.043)`,"sidebar-foreground":`oklch(0.985 0.001 106.423)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.985 0.001 106.423)`,"sidebar-accent":`oklch(0.268 0.007 34.298)`,"sidebar-accent-foreground":`oklch(0.985 0.001 106.423)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.553 0.013 58.071)`}},{name:`zinc`,title:`Zinc`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.141 0.005 285.823)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.141 0.005 285.823)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.141 0.005 285.823)`,primary:`oklch(0.21 0.006 285.885)`,"primary-foreground":`oklch(0.985 0 0)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,muted:`oklch(0.967 0.001 286.375)`,"muted-foreground":`oklch(0.552 0.016 285.938)`,accent:`oklch(0.967 0.001 286.375)`,"accent-foreground":`oklch(0.21 0.006 285.885)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.92 0.004 286.32)`,input:`oklch(0.92 0.004 286.32)`,ring:`oklch(0.705 0.015 286.067)`,"chart-1":`oklch(0.274 0.006 286.033)`,"chart-2":`oklch(0.37 0.013 285.805)`,"chart-3":`oklch(0.442 0.017 285.786)`,"chart-4":`oklch(0.552 0.016 285.938)`,"chart-5":`oklch(0.65 0.006 286.286)`,radius:`0.625rem`,sidebar:`oklch(0.985 0 0)`,"sidebar-foreground":`oklch(0.141 0.005 285.823)`,"sidebar-primary":`oklch(0.21 0.006 285.885)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.967 0.001 286.375)`,"sidebar-accent-foreground":`oklch(0.21 0.006 285.885)`,"sidebar-border":`oklch(0.92 0.004 286.32)`,"sidebar-ring":`oklch(0.705 0.015 286.067)`},dark:{background:`oklch(0.141 0.005 285.823)`,foreground:`oklch(0.985 0 0)`,card:`oklch(0.21 0.006 285.885)`,"card-foreground":`oklch(0.985 0 0)`,popover:`oklch(0.21 0.006 285.885)`,"popover-foreground":`oklch(0.985 0 0)`,primary:`oklch(0.92 0.004 286.32)`,"primary-foreground":`oklch(0.21 0.006 285.885)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,muted:`oklch(0.274 0.006 286.033)`,"muted-foreground":`oklch(0.705 0.015 286.067)`,accent:`oklch(0.274 0.006 286.033)`,"accent-foreground":`oklch(0.985 0 0)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.552 0.016 285.938)`,"chart-1":`oklch(0.8 0.006 286.286)`,"chart-2":`oklch(0.72 0.016 285.938)`,"chart-3":`oklch(0.65 0.017 285.786)`,"chart-4":`oklch(0.58 0.013 285.805)`,"chart-5":`oklch(0.52 0.006 286.033)`,sidebar:`oklch(0.21 0.006 285.885)`,"sidebar-foreground":`oklch(0.985 0 0)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.274 0.006 286.033)`,"sidebar-accent-foreground":`oklch(0.985 0 0)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.552 0.016 285.938)`}},{name:`mauve`,title:`Mauve`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.145 0.008 326)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.145 0.008 326)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.145 0.008 326)`,primary:`oklch(0.212 0.019 322.12)`,"primary-foreground":`oklch(0.985 0 0)`,secondary:`oklch(0.96 0.003 325.6)`,"secondary-foreground":`oklch(0.212 0.019 322.12)`,muted:`oklch(0.96 0.003 325.6)`,"muted-foreground":`oklch(0.542 0.034 322.5)`,accent:`oklch(0.96 0.003 325.6)`,"accent-foreground":`oklch(0.212 0.019 322.12)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.922 0.005 325.62)`,input:`oklch(0.922 0.005 325.62)`,ring:`oklch(0.711 0.019 323.02)`,"chart-1":`oklch(0.263 0.024 320.12)`,"chart-2":`oklch(0.364 0.029 323.89)`,"chart-3":`oklch(0.435 0.029 321.78)`,"chart-4":`oklch(0.542 0.034 322.5)`,"chart-5":`oklch(0.65 0.012 325.68)`,radius:`0.625rem`,sidebar:`oklch(0.985 0 0)`,"sidebar-foreground":`oklch(0.145 0.008 326)`,"sidebar-primary":`oklch(0.212 0.019 322.12)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.96 0.003 325.6)`,"sidebar-accent-foreground":`oklch(0.212 0.019 322.12)`,"sidebar-border":`oklch(0.922 0.005 325.62)`,"sidebar-ring":`oklch(0.711 0.019 323.02)`},dark:{background:`oklch(0.145 0.008 326)`,foreground:`oklch(0.985 0 0)`,card:`oklch(0.212 0.019 322.12)`,"card-foreground":`oklch(0.985 0 0)`,popover:`oklch(0.212 0.019 322.12)`,"popover-foreground":`oklch(0.985 0 0)`,primary:`oklch(0.922 0.005 325.62)`,"primary-foreground":`oklch(0.212 0.019 322.12)`,secondary:`oklch(0.263 0.024 320.12)`,"secondary-foreground":`oklch(0.985 0 0)`,muted:`oklch(0.263 0.024 320.12)`,"muted-foreground":`oklch(0.711 0.019 323.02)`,accent:`oklch(0.263 0.024 320.12)`,"accent-foreground":`oklch(0.985 0 0)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.542 0.034 322.5)`,"chart-1":`oklch(0.8 0.012 325.68)`,"chart-2":`oklch(0.72 0.034 322.5)`,"chart-3":`oklch(0.65 0.029 321.78)`,"chart-4":`oklch(0.58 0.029 323.89)`,"chart-5":`oklch(0.52 0.024 320.12)`,sidebar:`oklch(0.212 0.019 322.12)`,"sidebar-foreground":`oklch(0.985 0 0)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.985 0 0)`,"sidebar-accent":`oklch(0.263 0.024 320.12)`,"sidebar-accent-foreground":`oklch(0.985 0 0)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.542 0.034 322.5)`}},{name:`olive`,title:`Olive`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.153 0.006 107.1)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.153 0.006 107.1)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.153 0.006 107.1)`,primary:`oklch(0.228 0.013 107.4)`,"primary-foreground":`oklch(0.988 0.003 106.5)`,secondary:`oklch(0.966 0.005 106.5)`,"secondary-foreground":`oklch(0.228 0.013 107.4)`,muted:`oklch(0.966 0.005 106.5)`,"muted-foreground":`oklch(0.58 0.031 107.3)`,accent:`oklch(0.966 0.005 106.5)`,"accent-foreground":`oklch(0.228 0.013 107.4)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.93 0.007 106.5)`,input:`oklch(0.93 0.007 106.5)`,ring:`oklch(0.737 0.021 106.9)`,"chart-1":`oklch(0.286 0.016 107.4)`,"chart-2":`oklch(0.394 0.023 107.4)`,"chart-3":`oklch(0.466 0.025 107.3)`,"chart-4":`oklch(0.58 0.031 107.3)`,"chart-5":`oklch(0.65 0.011 106.6)`,radius:`0.625rem`,sidebar:`oklch(0.988 0.003 106.5)`,"sidebar-foreground":`oklch(0.153 0.006 107.1)`,"sidebar-primary":`oklch(0.228 0.013 107.4)`,"sidebar-primary-foreground":`oklch(0.988 0.003 106.5)`,"sidebar-accent":`oklch(0.966 0.005 106.5)`,"sidebar-accent-foreground":`oklch(0.228 0.013 107.4)`,"sidebar-border":`oklch(0.93 0.007 106.5)`,"sidebar-ring":`oklch(0.737 0.021 106.9)`},dark:{background:`oklch(0.153 0.006 107.1)`,foreground:`oklch(0.988 0.003 106.5)`,card:`oklch(0.228 0.013 107.4)`,"card-foreground":`oklch(0.988 0.003 106.5)`,popover:`oklch(0.228 0.013 107.4)`,"popover-foreground":`oklch(0.988 0.003 106.5)`,primary:`oklch(0.93 0.007 106.5)`,"primary-foreground":`oklch(0.228 0.013 107.4)`,secondary:`oklch(0.286 0.016 107.4)`,"secondary-foreground":`oklch(0.988 0.003 106.5)`,muted:`oklch(0.286 0.016 107.4)`,"muted-foreground":`oklch(0.737 0.021 106.9)`,accent:`oklch(0.286 0.016 107.4)`,"accent-foreground":`oklch(0.988 0.003 106.5)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.58 0.031 107.3)`,"chart-1":`oklch(0.8 0.011 106.6)`,"chart-2":`oklch(0.72 0.031 107.3)`,"chart-3":`oklch(0.65 0.025 107.3)`,"chart-4":`oklch(0.58 0.023 107.4)`,"chart-5":`oklch(0.52 0.016 107.4)`,sidebar:`oklch(0.228 0.013 107.4)`,"sidebar-foreground":`oklch(0.988 0.003 106.5)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.988 0.003 106.5)`,"sidebar-accent":`oklch(0.286 0.016 107.4)`,"sidebar-accent-foreground":`oklch(0.988 0.003 106.5)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.58 0.031 107.3)`}},{name:`mist`,title:`Mist`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.148 0.004 228.8)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.148 0.004 228.8)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.148 0.004 228.8)`,primary:`oklch(0.218 0.008 223.9)`,"primary-foreground":`oklch(0.987 0.002 197.1)`,secondary:`oklch(0.963 0.002 197.1)`,"secondary-foreground":`oklch(0.218 0.008 223.9)`,muted:`oklch(0.963 0.002 197.1)`,"muted-foreground":`oklch(0.56 0.021 213.5)`,accent:`oklch(0.963 0.002 197.1)`,"accent-foreground":`oklch(0.218 0.008 223.9)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.925 0.005 214.3)`,input:`oklch(0.925 0.005 214.3)`,ring:`oklch(0.723 0.014 214.4)`,"chart-1":`oklch(0.275 0.011 216.9)`,"chart-2":`oklch(0.378 0.015 216)`,"chart-3":`oklch(0.45 0.017 213.2)`,"chart-4":`oklch(0.56 0.021 213.5)`,"chart-5":`oklch(0.65 0.007 219.6)`,radius:`0.625rem`,sidebar:`oklch(0.987 0.002 197.1)`,"sidebar-foreground":`oklch(0.148 0.004 228.8)`,"sidebar-primary":`oklch(0.218 0.008 223.9)`,"sidebar-primary-foreground":`oklch(0.987 0.002 197.1)`,"sidebar-accent":`oklch(0.963 0.002 197.1)`,"sidebar-accent-foreground":`oklch(0.218 0.008 223.9)`,"sidebar-border":`oklch(0.925 0.005 214.3)`,"sidebar-ring":`oklch(0.723 0.014 214.4)`},dark:{background:`oklch(0.148 0.004 228.8)`,foreground:`oklch(0.987 0.002 197.1)`,card:`oklch(0.218 0.008 223.9)`,"card-foreground":`oklch(0.987 0.002 197.1)`,popover:`oklch(0.218 0.008 223.9)`,"popover-foreground":`oklch(0.987 0.002 197.1)`,primary:`oklch(0.925 0.005 214.3)`,"primary-foreground":`oklch(0.218 0.008 223.9)`,secondary:`oklch(0.275 0.011 216.9)`,"secondary-foreground":`oklch(0.987 0.002 197.1)`,muted:`oklch(0.275 0.011 216.9)`,"muted-foreground":`oklch(0.723 0.014 214.4)`,accent:`oklch(0.275 0.011 216.9)`,"accent-foreground":`oklch(0.987 0.002 197.1)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.56 0.021 213.5)`,"chart-1":`oklch(0.8 0.007 219.6)`,"chart-2":`oklch(0.72 0.021 213.5)`,"chart-3":`oklch(0.65 0.017 213.2)`,"chart-4":`oklch(0.58 0.015 216)`,"chart-5":`oklch(0.52 0.011 216.9)`,sidebar:`oklch(0.218 0.008 223.9)`,"sidebar-foreground":`oklch(0.987 0.002 197.1)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.987 0.002 197.1)`,"sidebar-accent":`oklch(0.275 0.011 216.9)`,"sidebar-accent-foreground":`oklch(0.987 0.002 197.1)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.56 0.021 213.5)`}},{name:`taupe`,title:`Taupe`,kind:`base`,light:{background:`oklch(1 0 0)`,foreground:`oklch(0.147 0.004 49.3)`,card:`oklch(1 0 0)`,"card-foreground":`oklch(0.147 0.004 49.3)`,popover:`oklch(1 0 0)`,"popover-foreground":`oklch(0.147 0.004 49.3)`,primary:`oklch(0.214 0.009 43.1)`,"primary-foreground":`oklch(0.986 0.002 67.8)`,secondary:`oklch(0.96 0.002 17.2)`,"secondary-foreground":`oklch(0.214 0.009 43.1)`,muted:`oklch(0.96 0.002 17.2)`,"muted-foreground":`oklch(0.547 0.021 43.1)`,accent:`oklch(0.96 0.002 17.2)`,"accent-foreground":`oklch(0.214 0.009 43.1)`,destructive:`oklch(0.577 0.245 27.325)`,border:`oklch(0.922 0.005 34.3)`,input:`oklch(0.922 0.005 34.3)`,ring:`oklch(0.714 0.014 41.2)`,"chart-1":`oklch(0.268 0.011 36.5)`,"chart-2":`oklch(0.367 0.016 35.7)`,"chart-3":`oklch(0.438 0.017 39.3)`,"chart-4":`oklch(0.547 0.021 43.1)`,"chart-5":`oklch(0.65 0.007 39.5)`,radius:`0.625rem`,sidebar:`oklch(0.986 0.002 67.8)`,"sidebar-foreground":`oklch(0.147 0.004 49.3)`,"sidebar-primary":`oklch(0.214 0.009 43.1)`,"sidebar-primary-foreground":`oklch(0.986 0.002 67.8)`,"sidebar-accent":`oklch(0.96 0.002 17.2)`,"sidebar-accent-foreground":`oklch(0.214 0.009 43.1)`,"sidebar-border":`oklch(0.922 0.005 34.3)`,"sidebar-ring":`oklch(0.714 0.014 41.2)`},dark:{background:`oklch(0.147 0.004 49.3)`,foreground:`oklch(0.986 0.002 67.8)`,card:`oklch(0.214 0.009 43.1)`,"card-foreground":`oklch(0.986 0.002 67.8)`,popover:`oklch(0.214 0.009 43.1)`,"popover-foreground":`oklch(0.986 0.002 67.8)`,primary:`oklch(0.922 0.005 34.3)`,"primary-foreground":`oklch(0.214 0.009 43.1)`,secondary:`oklch(0.268 0.011 36.5)`,"secondary-foreground":`oklch(0.986 0.002 67.8)`,muted:`oklch(0.268 0.011 36.5)`,"muted-foreground":`oklch(0.714 0.014 41.2)`,accent:`oklch(0.268 0.011 36.5)`,"accent-foreground":`oklch(0.986 0.002 67.8)`,destructive:`oklch(0.704 0.191 22.216)`,border:`oklch(1 0 0 / 10%)`,input:`oklch(1 0 0 / 15%)`,ring:`oklch(0.547 0.021 43.1)`,"chart-1":`oklch(0.8 0.007 39.5)`,"chart-2":`oklch(0.72 0.021 43.1)`,"chart-3":`oklch(0.65 0.017 39.3)`,"chart-4":`oklch(0.58 0.016 35.7)`,"chart-5":`oklch(0.52 0.011 36.5)`,sidebar:`oklch(0.214 0.009 43.1)`,"sidebar-foreground":`oklch(0.986 0.002 67.8)`,"sidebar-primary":`oklch(0.488 0.243 264.376)`,"sidebar-primary-foreground":`oklch(0.986 0.002 67.8)`,"sidebar-accent":`oklch(0.268 0.011 36.5)`,"sidebar-accent-foreground":`oklch(0.986 0.002 67.8)`,"sidebar-border":`oklch(1 0 0 / 10%)`,"sidebar-ring":`oklch(0.547 0.021 43.1)`}}],Nf=[{name:`amber`,title:`Amber`,kind:`accent`,light:{primary:`oklch(0.555 0.163 48.998)`,"primary-foreground":`oklch(0.987 0.022 95.277)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.879 0.169 91.605)`,"chart-2":`oklch(0.769 0.188 70.08)`,"chart-3":`oklch(0.666 0.179 58.318)`,"chart-4":`oklch(0.555 0.163 48.998)`,"chart-5":`oklch(0.473 0.137 46.201)`,"sidebar-primary":`oklch(0.666 0.179 58.318)`,"sidebar-primary-foreground":`oklch(0.987 0.022 95.277)`},dark:{primary:`oklch(0.473 0.137 46.201)`,"primary-foreground":`oklch(0.987 0.022 95.277)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.879 0.169 91.605)`,"chart-2":`oklch(0.769 0.188 70.08)`,"chart-3":`oklch(0.666 0.179 58.318)`,"chart-4":`oklch(0.555 0.163 48.998)`,"chart-5":`oklch(0.473 0.137 46.201)`,"sidebar-primary":`oklch(0.769 0.188 70.08)`,"sidebar-primary-foreground":`oklch(0.279 0.077 45.635)`}},{name:`blue`,title:`Blue`,kind:`accent`,light:{primary:`oklch(0.488 0.243 264.376)`,"primary-foreground":`oklch(0.97 0.014 254.604)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.809 0.105 251.813)`,"chart-2":`oklch(0.623 0.214 259.815)`,"chart-3":`oklch(0.546 0.245 262.881)`,"chart-4":`oklch(0.488 0.243 264.376)`,"chart-5":`oklch(0.424 0.199 265.638)`,"sidebar-primary":`oklch(0.546 0.245 262.881)`,"sidebar-primary-foreground":`oklch(0.97 0.014 254.604)`},dark:{primary:`oklch(0.424 0.199 265.638)`,"primary-foreground":`oklch(0.97 0.014 254.604)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.809 0.105 251.813)`,"chart-2":`oklch(0.623 0.214 259.815)`,"chart-3":`oklch(0.546 0.245 262.881)`,"chart-4":`oklch(0.488 0.243 264.376)`,"chart-5":`oklch(0.424 0.199 265.638)`,"sidebar-primary":`oklch(0.623 0.214 259.815)`,"sidebar-primary-foreground":`oklch(0.97 0.014 254.604)`}},{name:`cyan`,title:`Cyan`,kind:`accent`,light:{primary:`oklch(0.52 0.105 223.128)`,"primary-foreground":`oklch(0.984 0.019 200.873)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.865 0.127 207.078)`,"chart-2":`oklch(0.715 0.143 215.221)`,"chart-3":`oklch(0.609 0.126 221.723)`,"chart-4":`oklch(0.52 0.105 223.128)`,"chart-5":`oklch(0.45 0.085 224.283)`,"sidebar-primary":`oklch(0.609 0.126 221.723)`,"sidebar-primary-foreground":`oklch(0.984 0.019 200.873)`},dark:{primary:`oklch(0.45 0.085 224.283)`,"primary-foreground":`oklch(0.984 0.019 200.873)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.865 0.127 207.078)`,"chart-2":`oklch(0.715 0.143 215.221)`,"chart-3":`oklch(0.609 0.126 221.723)`,"chart-4":`oklch(0.52 0.105 223.128)`,"chart-5":`oklch(0.45 0.085 224.283)`,"sidebar-primary":`oklch(0.715 0.143 215.221)`,"sidebar-primary-foreground":`oklch(0.302 0.056 229.695)`}},{name:`emerald`,title:`Emerald`,kind:`accent`,light:{primary:`oklch(0.508 0.118 165.612)`,"primary-foreground":`oklch(0.979 0.021 166.113)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.845 0.143 164.978)`,"chart-2":`oklch(0.696 0.17 162.48)`,"chart-3":`oklch(0.596 0.145 163.225)`,"chart-4":`oklch(0.508 0.118 165.612)`,"chart-5":`oklch(0.432 0.095 166.913)`,"sidebar-primary":`oklch(0.596 0.145 163.225)`,"sidebar-primary-foreground":`oklch(0.979 0.021 166.113)`},dark:{primary:`oklch(0.432 0.095 166.913)`,"primary-foreground":`oklch(0.979 0.021 166.113)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.845 0.143 164.978)`,"chart-2":`oklch(0.696 0.17 162.48)`,"chart-3":`oklch(0.596 0.145 163.225)`,"chart-4":`oklch(0.508 0.118 165.612)`,"chart-5":`oklch(0.432 0.095 166.913)`,"sidebar-primary":`oklch(0.696 0.17 162.48)`,"sidebar-primary-foreground":`oklch(0.262 0.051 172.552)`}},{name:`fuchsia`,title:`Fuchsia`,kind:`accent`,light:{primary:`oklch(0.518 0.253 323.949)`,"primary-foreground":`oklch(0.977 0.017 320.058)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.833 0.145 321.434)`,"chart-2":`oklch(0.667 0.295 322.15)`,"chart-3":`oklch(0.591 0.293 322.896)`,"chart-4":`oklch(0.518 0.253 323.949)`,"chart-5":`oklch(0.452 0.211 324.591)`,"sidebar-primary":`oklch(0.591 0.293 322.896)`,"sidebar-primary-foreground":`oklch(0.977 0.017 320.058)`},dark:{primary:`oklch(0.452 0.211 324.591)`,"primary-foreground":`oklch(0.977 0.017 320.058)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.833 0.145 321.434)`,"chart-2":`oklch(0.667 0.295 322.15)`,"chart-3":`oklch(0.591 0.293 322.896)`,"chart-4":`oklch(0.518 0.253 323.949)`,"chart-5":`oklch(0.452 0.211 324.591)`,"sidebar-primary":`oklch(0.667 0.295 322.15)`,"sidebar-primary-foreground":`oklch(0.977 0.017 320.058)`}},{name:`green`,title:`Green`,kind:`accent`,light:{primary:`oklch(0.527 0.154 150.069)`,"primary-foreground":`oklch(0.982 0.018 155.826)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.871 0.15 154.449)`,"chart-2":`oklch(0.723 0.219 149.579)`,"chart-3":`oklch(0.627 0.194 149.214)`,"chart-4":`oklch(0.527 0.154 150.069)`,"chart-5":`oklch(0.448 0.119 151.328)`,"sidebar-primary":`oklch(0.627 0.194 149.214)`,"sidebar-primary-foreground":`oklch(0.982 0.018 155.826)`},dark:{primary:`oklch(0.448 0.119 151.328)`,"primary-foreground":`oklch(0.982 0.018 155.826)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.871 0.15 154.449)`,"chart-2":`oklch(0.723 0.219 149.579)`,"chart-3":`oklch(0.627 0.194 149.214)`,"chart-4":`oklch(0.527 0.154 150.069)`,"chart-5":`oklch(0.448 0.119 151.328)`,"sidebar-primary":`oklch(0.723 0.219 149.579)`,"sidebar-primary-foreground":`oklch(0.982 0.018 155.826)`}},{name:`indigo`,title:`Indigo`,kind:`accent`,light:{primary:`oklch(0.457 0.24 277.023)`,"primary-foreground":`oklch(0.962 0.018 272.314)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.785 0.115 274.713)`,"chart-2":`oklch(0.585 0.233 277.117)`,"chart-3":`oklch(0.511 0.262 276.966)`,"chart-4":`oklch(0.457 0.24 277.023)`,"chart-5":`oklch(0.398 0.195 277.366)`,"sidebar-primary":`oklch(0.511 0.262 276.966)`,"sidebar-primary-foreground":`oklch(0.962 0.018 272.314)`},dark:{primary:`oklch(0.398 0.195 277.366)`,"primary-foreground":`oklch(0.962 0.018 272.314)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.785 0.115 274.713)`,"chart-2":`oklch(0.585 0.233 277.117)`,"chart-3":`oklch(0.511 0.262 276.966)`,"chart-4":`oklch(0.457 0.24 277.023)`,"chart-5":`oklch(0.398 0.195 277.366)`,"sidebar-primary":`oklch(0.585 0.233 277.117)`,"sidebar-primary-foreground":`oklch(0.962 0.018 272.314)`}},{name:`lime`,title:`Lime`,kind:`accent`,light:{primary:`oklch(0.841 0.238 128.85)`,"primary-foreground":`oklch(0.405 0.101 131.063)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.897 0.196 126.665)`,"chart-2":`oklch(0.768 0.233 130.85)`,"chart-3":`oklch(0.648 0.2 131.684)`,"chart-4":`oklch(0.532 0.157 131.589)`,"chart-5":`oklch(0.453 0.124 130.933)`,"sidebar-primary":`oklch(0.648 0.2 131.684)`,"sidebar-primary-foreground":`oklch(0.986 0.031 120.757)`},dark:{primary:`oklch(0.768 0.233 130.85)`,"primary-foreground":`oklch(0.405 0.101 131.063)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.897 0.196 126.665)`,"chart-2":`oklch(0.768 0.233 130.85)`,"chart-3":`oklch(0.648 0.2 131.684)`,"chart-4":`oklch(0.532 0.157 131.589)`,"chart-5":`oklch(0.453 0.124 130.933)`,"sidebar-primary":`oklch(0.768 0.233 130.85)`,"sidebar-primary-foreground":`oklch(0.274 0.072 132.109)`}},{name:`orange`,title:`Orange`,kind:`accent`,light:{primary:`oklch(0.553 0.195 38.402)`,"primary-foreground":`oklch(0.98 0.016 73.684)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.837 0.128 66.29)`,"chart-2":`oklch(0.705 0.213 47.604)`,"chart-3":`oklch(0.646 0.222 41.116)`,"chart-4":`oklch(0.553 0.195 38.402)`,"chart-5":`oklch(0.47 0.157 37.304)`,"sidebar-primary":`oklch(0.646 0.222 41.116)`,"sidebar-primary-foreground":`oklch(0.98 0.016 73.684)`},dark:{primary:`oklch(0.47 0.157 37.304)`,"primary-foreground":`oklch(0.98 0.016 73.684)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.837 0.128 66.29)`,"chart-2":`oklch(0.705 0.213 47.604)`,"chart-3":`oklch(0.646 0.222 41.116)`,"chart-4":`oklch(0.553 0.195 38.402)`,"chart-5":`oklch(0.47 0.157 37.304)`,"sidebar-primary":`oklch(0.705 0.213 47.604)`,"sidebar-primary-foreground":`oklch(0.98 0.016 73.684)`}},{name:`pink`,title:`Pink`,kind:`accent`,light:{primary:`oklch(0.525 0.223 3.958)`,"primary-foreground":`oklch(0.971 0.014 343.198)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.823 0.12 346.018)`,"chart-2":`oklch(0.656 0.241 354.308)`,"chart-3":`oklch(0.592 0.249 0.584)`,"chart-4":`oklch(0.525 0.223 3.958)`,"chart-5":`oklch(0.459 0.187 3.815)`,"sidebar-primary":`oklch(0.592 0.249 0.584)`,"sidebar-primary-foreground":`oklch(0.971 0.014 343.198)`},dark:{primary:`oklch(0.459 0.187 3.815)`,"primary-foreground":`oklch(0.971 0.014 343.198)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.823 0.12 346.018)`,"chart-2":`oklch(0.656 0.241 354.308)`,"chart-3":`oklch(0.592 0.249 0.584)`,"chart-4":`oklch(0.525 0.223 3.958)`,"chart-5":`oklch(0.459 0.187 3.815)`,"sidebar-primary":`oklch(0.656 0.241 354.308)`,"sidebar-primary-foreground":`oklch(0.971 0.014 343.198)`}},{name:`purple`,title:`Purple`,kind:`accent`,light:{primary:`oklch(0.496 0.265 301.924)`,"primary-foreground":`oklch(0.977 0.014 308.299)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.827 0.119 306.383)`,"chart-2":`oklch(0.627 0.265 303.9)`,"chart-3":`oklch(0.558 0.288 302.321)`,"chart-4":`oklch(0.496 0.265 301.924)`,"chart-5":`oklch(0.438 0.218 303.724)`,"sidebar-primary":`oklch(0.558 0.288 302.321)`,"sidebar-primary-foreground":`oklch(0.977 0.014 308.299)`},dark:{primary:`oklch(0.438 0.218 303.724)`,"primary-foreground":`oklch(0.977 0.014 308.299)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.827 0.119 306.383)`,"chart-2":`oklch(0.627 0.265 303.9)`,"chart-3":`oklch(0.558 0.288 302.321)`,"chart-4":`oklch(0.496 0.265 301.924)`,"chart-5":`oklch(0.438 0.218 303.724)`,"sidebar-primary":`oklch(0.627 0.265 303.9)`,"sidebar-primary-foreground":`oklch(0.977 0.014 308.299)`}},{name:`red`,title:`Red`,kind:`accent`,light:{primary:`oklch(0.505 0.213 27.518)`,"primary-foreground":`oklch(0.971 0.013 17.38)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.808 0.114 19.571)`,"chart-2":`oklch(0.637 0.237 25.331)`,"chart-3":`oklch(0.577 0.245 27.325)`,"chart-4":`oklch(0.505 0.213 27.518)`,"chart-5":`oklch(0.444 0.177 26.899)`,"sidebar-primary":`oklch(0.577 0.245 27.325)`,"sidebar-primary-foreground":`oklch(0.971 0.013 17.38)`},dark:{primary:`oklch(0.444 0.177 26.899)`,"primary-foreground":`oklch(0.971 0.013 17.38)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.808 0.114 19.571)`,"chart-2":`oklch(0.637 0.237 25.331)`,"chart-3":`oklch(0.577 0.245 27.325)`,"chart-4":`oklch(0.505 0.213 27.518)`,"chart-5":`oklch(0.444 0.177 26.899)`,"sidebar-primary":`oklch(0.637 0.237 25.331)`,"sidebar-primary-foreground":`oklch(0.971 0.013 17.38)`}},{name:`rose`,title:`Rose`,kind:`accent`,light:{primary:`oklch(0.514 0.222 16.935)`,"primary-foreground":`oklch(0.969 0.015 12.422)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.81 0.117 11.638)`,"chart-2":`oklch(0.645 0.246 16.439)`,"chart-3":`oklch(0.586 0.253 17.585)`,"chart-4":`oklch(0.514 0.222 16.935)`,"chart-5":`oklch(0.455 0.188 13.697)`,"sidebar-primary":`oklch(0.586 0.253 17.585)`,"sidebar-primary-foreground":`oklch(0.969 0.015 12.422)`},dark:{primary:`oklch(0.455 0.188 13.697)`,"primary-foreground":`oklch(0.969 0.015 12.422)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.81 0.117 11.638)`,"chart-2":`oklch(0.645 0.246 16.439)`,"chart-3":`oklch(0.586 0.253 17.585)`,"chart-4":`oklch(0.514 0.222 16.935)`,"chart-5":`oklch(0.455 0.188 13.697)`,sidebar:`oklch(0.21 0.006 285.885)`,"sidebar-primary":`oklch(0.645 0.246 16.439)`,"sidebar-primary-foreground":`oklch(0.969 0.015 12.422)`}},{name:`sky`,title:`Sky`,kind:`accent`,light:{primary:`oklch(0.5 0.134 242.749)`,"primary-foreground":`oklch(0.977 0.013 236.62)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.828 0.111 230.318)`,"chart-2":`oklch(0.685 0.169 237.323)`,"chart-3":`oklch(0.588 0.158 241.966)`,"chart-4":`oklch(0.5 0.134 242.749)`,"chart-5":`oklch(0.443 0.11 240.79)`,"sidebar-primary":`oklch(0.588 0.158 241.966)`,"sidebar-primary-foreground":`oklch(0.977 0.013 236.62)`},dark:{primary:`oklch(0.443 0.11 240.79)`,"primary-foreground":`oklch(0.977 0.013 236.62)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.828 0.111 230.318)`,"chart-2":`oklch(0.685 0.169 237.323)`,"chart-3":`oklch(0.588 0.158 241.966)`,"chart-4":`oklch(0.5 0.134 242.749)`,"chart-5":`oklch(0.443 0.11 240.79)`,"sidebar-primary":`oklch(0.685 0.169 237.323)`,"sidebar-primary-foreground":`oklch(0.293 0.066 243.157)`}},{name:`teal`,title:`Teal`,kind:`accent`,light:{primary:`oklch(0.511 0.096 186.391)`,"primary-foreground":`oklch(0.984 0.014 180.72)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.855 0.138 181.071)`,"chart-2":`oklch(0.704 0.14 182.503)`,"chart-3":`oklch(0.6 0.118 184.704)`,"chart-4":`oklch(0.511 0.096 186.391)`,"chart-5":`oklch(0.437 0.078 188.216)`,"sidebar-primary":`oklch(0.6 0.118 184.704)`,"sidebar-primary-foreground":`oklch(0.984 0.014 180.72)`},dark:{primary:`oklch(0.437 0.078 188.216)`,"primary-foreground":`oklch(0.984 0.014 180.72)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.855 0.138 181.071)`,"chart-2":`oklch(0.704 0.14 182.503)`,"chart-3":`oklch(0.6 0.118 184.704)`,"chart-4":`oklch(0.511 0.096 186.391)`,"chart-5":`oklch(0.437 0.078 188.216)`,"sidebar-primary":`oklch(0.704 0.14 182.503)`,"sidebar-primary-foreground":`oklch(0.277 0.046 192.524)`}},{name:`violet`,title:`Violet`,kind:`accent`,light:{primary:`oklch(0.491 0.27 292.581)`,"primary-foreground":`oklch(0.969 0.016 293.756)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.811 0.111 293.571)`,"chart-2":`oklch(0.606 0.25 292.717)`,"chart-3":`oklch(0.541 0.281 293.009)`,"chart-4":`oklch(0.491 0.27 292.581)`,"chart-5":`oklch(0.432 0.232 292.759)`,"sidebar-primary":`oklch(0.541 0.281 293.009)`,"sidebar-primary-foreground":`oklch(0.969 0.016 293.756)`},dark:{primary:`oklch(0.432 0.232 292.759)`,"primary-foreground":`oklch(0.969 0.016 293.756)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.811 0.111 293.571)`,"chart-2":`oklch(0.606 0.25 292.717)`,"chart-3":`oklch(0.541 0.281 293.009)`,"chart-4":`oklch(0.491 0.27 292.581)`,"chart-5":`oklch(0.432 0.232 292.759)`,"sidebar-primary":`oklch(0.606 0.25 292.717)`,"sidebar-primary-foreground":`oklch(0.969 0.016 293.756)`}},{name:`yellow`,title:`Yellow`,kind:`accent`,light:{primary:`oklch(0.852 0.199 91.936)`,"primary-foreground":`oklch(0.421 0.095 57.708)`,secondary:`oklch(0.967 0.001 286.375)`,"secondary-foreground":`oklch(0.21 0.006 285.885)`,"chart-1":`oklch(0.905 0.182 98.111)`,"chart-2":`oklch(0.795 0.184 86.047)`,"chart-3":`oklch(0.681 0.162 75.834)`,"chart-4":`oklch(0.554 0.135 66.442)`,"chart-5":`oklch(0.476 0.114 61.907)`,"sidebar-primary":`oklch(0.681 0.162 75.834)`,"sidebar-primary-foreground":`oklch(0.987 0.026 102.212)`},dark:{primary:`oklch(0.795 0.184 86.047)`,"primary-foreground":`oklch(0.421 0.095 57.708)`,secondary:`oklch(0.274 0.006 286.033)`,"secondary-foreground":`oklch(0.985 0 0)`,"chart-1":`oklch(0.905 0.182 98.111)`,"chart-2":`oklch(0.795 0.184 86.047)`,"chart-3":`oklch(0.681 0.162 75.834)`,"chart-4":`oklch(0.554 0.135 66.442)`,"chart-5":`oklch(0.476 0.114 61.907)`,"sidebar-primary":`oklch(0.795 0.184 86.047)`,"sidebar-primary-foreground":`oklch(0.987 0.026 102.212)`}}],Pf=[...Mf,...Nf];function Ff(e){return Pf.find(t=>t.name===e)}function If(e){if(typeof e!=`string`)return e;let t=Ff(e);if(t===void 0)throw Error(`no theme named "${e}"`);return t}var Lf=[`chart-1`,`chart-2`,`chart-3`,`chart-4`,`chart-5`];function Rf(e,t){let n=e[t],r={};for(let e of Lf){let t=n[e];t!==void 0&&(r[e]=t)}return r}function zf(e){return e===void 0?{}:{...e.sans===void 0?{}:{"font-sans":e.sans},...e.mono===void 0?{}:{"font-mono":e.mono},...e.heading===void 0?{}:{"font-heading":e.heading}}}function Bf(e){let t=If(e.base),n=e.accent===void 0?void 0:If(e.accent),r=e.chart===void 0?void 0:If(e.chart),i=e.radius,a=zf(e.fonts);return{light:{...t.light,...n?.light,...r===void 0?{}:Rf(r,`light`),...i===void 0?{}:{radius:i},...a},dark:{...t.dark,...n?.dark,...r===void 0?{}:Rf(r,`dark`)}}}var Vf={background:`var(--background)`,foreground:`var(--foreground)`,card:`var(--card)`,cardForeground:`var(--card-foreground)`,popover:`var(--popover)`,popoverForeground:`var(--popover-foreground)`,primary:`var(--primary)`,primaryForeground:`var(--primary-foreground)`,secondary:`var(--secondary)`,secondaryForeground:`var(--secondary-foreground)`,muted:`var(--muted)`,mutedForeground:`var(--muted-foreground)`,accent:`var(--accent)`,accentForeground:`var(--accent-foreground)`,destructive:`var(--destructive)`,border:`var(--border)`,input:`var(--input)`,ring:`var(--ring)`,chart1:`var(--chart-1)`,chart2:`var(--chart-2)`,chart3:`var(--chart-3)`,chart4:`var(--chart-4)`,chart5:`var(--chart-5)`,sidebar:`var(--sidebar)`,sidebarForeground:`var(--sidebar-foreground)`,sidebarPrimary:`var(--sidebar-primary)`,sidebarPrimaryForeground:`var(--sidebar-primary-foreground)`,sidebarAccent:`var(--sidebar-accent)`,sidebarAccentForeground:`var(--sidebar-accent-foreground)`,sidebarBorder:`var(--sidebar-border)`,sidebarRing:`var(--sidebar-ring)`,radius:`var(--radius)`};Vf.chart1,Vf.chart2,Vf.chart3,Vf.chart4,Vf.chart5;var Hf={sunken:`oklch(0.985 0 0)`,link:`oklch(0.5 0.2 258)`,"faint-foreground":`oklch(0.52 0 0)`,"border-strong":`oklch(0.85 0 0)`,selection:`oklch(0.5 0.2 258 / 0.18)`,success:`oklch(0.6 0.15 150)`,"success-foreground":`oklch(0.49 0.13 150)`,"success-subtle":`oklch(0.965 0.03 150)`,warning:`oklch(0.62 0.16 60)`,"warning-foreground":`oklch(0.52 0.13 60)`,"warning-subtle":`oklch(0.975 0.035 85)`,danger:`oklch(0.56 0.21 25)`,"danger-foreground":`oklch(0.52 0.2 25)`,"danger-subtle":`oklch(0.97 0.02 25)`,info:`oklch(0.58 0.2 258)`,"info-foreground":`oklch(0.5 0.2 258)`,"info-subtle":`oklch(0.97 0.02 258)`,neutral:`oklch(0.6 0 0)`,"neutral-foreground":`oklch(0.47 0 0)`,"neutral-subtle":`oklch(0.96 0 0)`,"code-keyword":`oklch(0.5 0.17 300)`,"code-string":`oklch(0.49 0.1 186)`,"code-number":`oklch(0.5 0.14 250)`,"code-function":`oklch(0.48 0.19 258)`,"code-property":`oklch(0.46 0.09 237)`,"code-type":`oklch(0.51 0.18 345)`,"code-tag":`oklch(0.49 0.15 300)`,overlay:`oklch(0 0 0 / 0.4)`,"shadow-color":`oklch(0 0 0 / 0.06)`,"shadow-color-strong":`oklch(0 0 0 / 0.08)`,"duration-fast":`150ms`,"duration-base":`200ms`,"duration-slow":`300ms`,"ease-standard":`cubic-bezier(0.2, 0, 0, 1)`,"ease-emphasized":`cubic-bezier(0.05, 0.7, 0.1, 1)`,"z-sticky":`10`,"z-header":`20`,"z-popover":`40`,"z-overlay":`50`,"z-toast":`60`},Uf={sunken:`oklch(0.175 0 0)`,link:`oklch(0.72 0.14 250)`,"faint-foreground":`oklch(0.64 0 0)`,"border-strong":`oklch(0.48 0 0)`,selection:`oklch(0.72 0.14 250 / 0.3)`,success:`oklch(0.68 0.15 150)`,"success-foreground":`oklch(0.76 0.15 150)`,"success-subtle":`oklch(0.21 0.04 150)`,warning:`oklch(0.8 0.15 75)`,"warning-foreground":`oklch(0.83 0.14 78)`,"warning-subtle":`oklch(0.21 0.035 70)`,danger:`oklch(0.64 0.2 25)`,"danger-foreground":`oklch(0.72 0.17 22)`,"danger-subtle":`oklch(0.21 0.045 25)`,info:`oklch(0.66 0.16 252)`,"info-foreground":`oklch(0.74 0.13 250)`,"info-subtle":`oklch(0.21 0.045 258)`,neutral:`oklch(0.55 0 0)`,"neutral-foreground":`oklch(0.72 0 0)`,"neutral-subtle":`oklch(0.215 0 0)`,"code-keyword":`oklch(0.77 0.13 300)`,"code-string":`oklch(0.8 0.1 186)`,"code-number":`oklch(0.79 0.11 250)`,"code-function":`oklch(0.79 0.12 258)`,"code-property":`oklch(0.83 0.06 237)`,"code-type":`oklch(0.79 0.13 345)`,"code-tag":`oklch(0.77 0.13 300)`,overlay:`oklch(0 0 0 / 0.6)`,"shadow-color":`oklch(0 0 0 / 0.32)`,"shadow-color-strong":`oklch(0 0 0 / 0.5)`},Wf=[`compact`,`comfortable`,`spacious`],Gf={compact:{spacing:`0.225rem`,"card-spacing":`calc(var(--spacing) * 4)`},comfortable:{spacing:`0.25rem`,"card-spacing":`calc(var(--spacing) * 4)`},spacious:{spacing:`0.285rem`,"card-spacing":`calc(var(--spacing) * 4)`}},Kf={border:`oklch(0.45 0 0)`,input:`oklch(0.45 0 0)`,"border-strong":`oklch(0.3 0 0)`,"sidebar-border":`oklch(0.45 0 0)`,"muted-foreground":`oklch(0.35 0 0)`,"faint-foreground":`oklch(0.4 0 0)`,ring:`oklch(0.2 0 0)`,"sidebar-ring":`oklch(0.2 0 0)`},qf={border:`oklch(0.75 0 0)`,input:`oklch(0.75 0 0)`,"border-strong":`oklch(0.88 0 0)`,"sidebar-border":`oklch(0.75 0 0)`,"muted-foreground":`oklch(0.86 0 0)`,"faint-foreground":`oklch(0.8 0 0)`,ring:`oklch(0.96 0 0)`,"sidebar-ring":`oklch(0.96 0 0)`};function Jf(e){let t=Bf(e),n=e.contrast===`high`;return{light:{...t.light,...Hf,...e.density===void 0?{}:Gf[e.density],...e.tokens?.light,...n?Kf:{}},dark:{...t.dark,...Uf,...e.tokens?.dark,...n?qf:{}}}}function Yf(e){return Object.entries(e).map(([e,t])=>`  --${e}: ${t};`).join(`
`)}function Xf(e,t=`:root`){return`${e===void 0?``:`${t} {\n${Yf(Gf[e])}\n}\n`}${Wf.map(e=>`${t===`:root`?``:`${t} `}[data-density="${e}"] {\n${Yf(Gf[e])}\n}`).join(`
`)}`}function Zf(e){let t=e.scope??`:root`,n=e.dark??`.dark`,{light:r,dark:i}=Jf(e),a=n===`media`?void 0:t===`:root`?n:`${n} ${t}, ${t}${n}`;function o(e){return a===void 0?`@media (prefers-color-scheme: dark) {\n  ${t} {\n${Yf(e)}\n  }\n}`:`${a} {\n${Yf(e)}\n}`}let s=e.contrast===`system`?`\n@media (prefers-contrast: more) {\n${t} {\n${Yf(Kf)}\n}\n${o(qf)}\n}`:``;return`@layer barq.theme {\n${t} {\n${Yf(r)}\n}\n${o(i)}\n${Xf(void 0,t)}${s}\n}`}var Qf=`
${Zf({base:`neutral`,accent:`emerald`})}

:root {
  --exp-bg: var(--arc-bg, #090b0f);
  --exp-surface: var(--arc-surface, #11151c);
  --exp-surface-2: var(--arc-surface-2, #171c26);
  --exp-surface-hover: #1d2431;
  --exp-border: var(--arc-border, rgba(255, 255, 255, 0.08));
  --exp-border-strong: rgba(255, 255, 255, 0.16);
  --exp-text: var(--arc-fg, #f1f5f9);
  --exp-text-muted: var(--arc-fg-muted, #94a3b8);
  --exp-text-dim: #64748b;
  --exp-accent: #10b981;
  --exp-accent-strong: #34d399;
  --exp-accent-soft: rgba(16, 185, 129, 0.12);
  --exp-accent-border: rgba(16, 185, 129, 0.32);
  --exp-danger: #f43f5e;
  --exp-danger-soft: rgba(244, 63, 94, 0.12);
  --exp-warn: #f59e0b;
  --exp-warn-soft: rgba(245, 158, 11, 0.14);
  --exp-info: #38bdf8;
  --exp-info-soft: rgba(56, 189, 248, 0.12);
  --exp-radius: 10px;
  --exp-radius-sm: 6px;
  --exp-font: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  --exp-mono: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}

:root[data-theme="light"] {
  --exp-bg: #f6f8fa;
  --exp-surface: #ffffff;
  --exp-surface-2: #f1f5f9;
  --exp-surface-hover: #e8eef5;
  --exp-border: rgba(15, 23, 42, 0.09);
  --exp-border-strong: rgba(15, 23, 42, 0.18);
  --exp-text: #0f172a;
  --exp-text-muted: #475569;
  --exp-text-dim: #64748b;
  --exp-accent: #059669;
  --exp-accent-strong: #047857;
  --exp-accent-soft: rgba(5, 150, 105, 0.1);
  --exp-accent-border: rgba(5, 150, 105, 0.3);
  --exp-danger: #e11d48;
  --exp-danger-soft: rgba(225, 29, 72, 0.1);
  --exp-warn: #d97706;
  --exp-warn-soft: rgba(217, 119, 6, 0.12);
  --exp-info: #0284c7;
  --exp-info-soft: rgba(2, 132, 199, 0.1);
}

*, *::before, *::after { box-sizing: border-box; }

html, body {
  margin: 0;
  padding: 0;
  background: var(--exp-bg);
  color: var(--exp-text);
  font-family: var(--exp-font);
  font-size: 14px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
  min-height: 100vh;
}

a {
  color: inherit;
  text-decoration: none;
}

button, input, select {
  font: inherit;
  color: inherit;
}

.exp-shell {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
}

/* Sticky Top Header */
.exp-header {
  position: sticky;
  top: 0;
  z-index: 40;
  background: color-mix(in srgb, var(--exp-surface) 88%, transparent);
  backdrop-filter: blur(12px);
  border-bottom: 1px solid var(--exp-border);
}

.exp-header-inner {
  max-width: 1320px;
  margin: 0 auto;
  padding: 10px 18px;
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: nowrap;
}

@media (max-width: 1080px) {
  .exp-header-inner {
    flex-wrap: wrap;
  }
}

.exp-brand {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  font-weight: 650;
  font-size: 15px;
  letter-spacing: -0.02em;
  white-space: nowrap;
  cursor: pointer;
}

.exp-brand-mark {
  width: 28px;
  height: 28px;
  border-radius: 8px;
  background: linear-gradient(135deg, #10b981 0%, #059669 100%);
  color: #fff;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-weight: 800;
  font-size: 15px;
  box-shadow: 0 2px 10px rgba(16, 185, 129, 0.35);
}

.exp-net-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 9px;
  border-radius: 999px;
  font-size: 11.5px;
  font-weight: 600;
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border: 1px solid var(--exp-accent-border);
  white-space: nowrap;
}

.exp-pulse {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--exp-accent);
  box-shadow: 0 0 0 0 rgba(16, 185, 129, 0.6);
  animation: exp-pulse 2s infinite;
}

@keyframes exp-pulse {
  0% { box-shadow: 0 0 0 0 rgba(16, 185, 129, 0.55); }
  70% { box-shadow: 0 0 0 6px rgba(16, 185, 129, 0); }
  100% { box-shadow: 0 0 0 0 rgba(16, 185, 129, 0); }
}

.exp-search-form {
  flex: 1 1 200px;
  min-width: 160px;
  max-width: 390px;
  position: relative;
  display: flex;
  align-items: center;
}

.exp-search-icon {
  position: absolute;
  left: 11px;
  color: var(--exp-text-dim);
  pointer-events: none;
  display: inline-flex;
}

.exp-search-input {
  width: 100%;
  height: 36px;
  padding: 0 64px 0 34px;
  border-radius: 8px;
  border: 1px solid var(--exp-border);
  background: var(--exp-bg);
  color: var(--exp-text);
  font-size: 13px;
  outline: none;
  transition: border-color 140ms, box-shadow 140ms;
}

.exp-search-input:focus {
  border-color: var(--exp-accent);
  box-shadow: 0 0 0 3px var(--exp-accent-soft);
}

.exp-search-input::placeholder {
  color: var(--exp-text-dim);
}

.exp-search-kbd {
  position: absolute;
  right: 8px;
  padding: 2px 6px;
  font-size: 11px;
  font-family: var(--exp-mono);
  color: var(--exp-text-dim);
  border: 1px solid var(--exp-border);
  border-radius: 4px;
  background: var(--exp-surface);
  pointer-events: none;
}

.exp-nav {
  display: flex;
  align-items: center;
  gap: 4px;
}

.exp-nav-link {
  padding: 6px 11px;
  border-radius: 7px;
  font-size: 13px;
  font-weight: 500;
  color: var(--exp-text-muted);
  cursor: pointer;
  border: 1px solid transparent;
  background: transparent;
  transition: background 120ms, color 120ms;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-nav-link:hover {
  background: var(--exp-surface-2);
  color: var(--exp-text);
}

.exp-nav-link.active {
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border-color: var(--exp-accent-border);
}

.exp-header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
}

.exp-icon-btn {
  height: 34px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color 120ms, color 120ms, background 120ms;
}

.exp-icon-btn:hover {
  color: var(--exp-text);
  border-color: var(--exp-border-strong);
  background: var(--exp-surface-hover);
}

.exp-icon-btn.live {
  color: var(--exp-accent-strong);
  border-color: var(--exp-accent-border);
  background: var(--exp-accent-soft);
}

/* Main Content */
.exp-main {
  flex: 1;
  width: 100%;
  max-width: 1320px;
  margin: 0 auto;
  padding: 24px 20px 48px;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.exp-page-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
  flex-wrap: wrap;
}

.exp-title {
  margin: 0;
  font-size: 20px;
  font-weight: 650;
  letter-spacing: -0.02em;
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.exp-subtitle {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--exp-text-muted);
}

/* Cards & Grids */
.exp-card {
  background: var(--exp-surface);
  border: 1px solid var(--exp-border);
  border-radius: var(--exp-radius);
  overflow: hidden;
}

.exp-card-head {
  padding: 13px 16px;
  border-bottom: 1px solid var(--exp-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.exp-card-title {
  margin: 0;
  font-size: 13.5px;
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.exp-card-body {
  padding: 16px;
}

.exp-kpi-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 14px;
}

.exp-kpi {
  background: var(--exp-surface);
  border: 1px solid var(--exp-border);
  border-radius: var(--exp-radius);
  padding: 16px 18px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.exp-kpi-label {
  font-size: 12px;
  font-weight: 500;
  color: var(--exp-text-muted);
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.exp-kpi-value {
  font-size: 24px;
  font-weight: 700;
  letter-spacing: -0.02em;
  font-variant-numeric: tabular-nums;
}

.exp-kpi-sub {
  font-size: 12px;
  color: var(--exp-text-dim);
}

.exp-split {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 16px;
}

@media (max-width: 960px) {
  .exp-split { grid-template-columns: 1fr; }
}

/* Chainweb Chain Grid */
.exp-chain-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
  gap: 8px;
  padding: 14px 16px;
}

.exp-chain-tile {
  padding: 9px 10px;
  border-radius: 8px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  display: flex;
  flex-direction: column;
  gap: 4px;
  cursor: pointer;
  text-align: left;
  transition: border-color 120ms, background 120ms, transform 120ms;
}

.exp-chain-tile:hover {
  border-color: var(--exp-accent-border);
  background: var(--exp-surface-hover);
  transform: translateY(-1px);
}

.exp-chain-tile-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  font-weight: 650;
}

.exp-chain-tile-meta {
  font-size: 11px;
  color: var(--exp-text-muted);
  font-variant-numeric: tabular-nums;
  display: flex;
  justify-content: space-between;
}

/* Tables */
.exp-table-wrap {
  width: 100%;
  overflow-x: auto;
}

.exp-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}

.exp-table th {
  text-align: left;
  padding: 10px 14px;
  font-size: 11.5px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--exp-text-dim);
  border-bottom: 1px solid var(--exp-border);
  white-space: nowrap;
}

.exp-table td {
  padding: 11px 14px;
  border-bottom: 1px solid var(--exp-border);
  vertical-align: middle;
  font-variant-numeric: tabular-nums;
}

.exp-table tbody tr:last-child td {
  border-bottom: none;
}

.exp-table tbody tr:hover {
  background: color-mix(in srgb, var(--exp-surface-2) 65%, transparent);
}

/* Badges & Links */
.exp-mono {
  font-family: var(--exp-mono);
  font-size: 12.5px;
}

.exp-link {
  color: var(--exp-accent-strong);
  cursor: pointer;
  transition: opacity 120ms;
}

.exp-link:hover {
  text-decoration: underline;
}

.exp-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 11.5px;
  font-weight: 600;
  white-space: nowrap;
}

.exp-badge.success {
  background: var(--exp-accent-soft);
  color: var(--exp-accent-strong);
  border: 1px solid var(--exp-accent-border);
}

.exp-badge.failure {
  background: var(--exp-danger-soft);
  color: var(--exp-danger);
  border: 1px solid rgba(244, 63, 94, 0.3);
}

.exp-badge.pending {
  background: var(--exp-warn-soft);
  color: var(--exp-warn);
  border: 1px solid rgba(245, 158, 11, 0.3);
}

.exp-badge.neutral {
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
  border: 1px solid var(--exp-border);
}

.exp-badge.info {
  background: var(--exp-info-soft);
  color: var(--exp-info);
  border: 1px solid rgba(56, 189, 248, 0.3);
}

.exp-chain-pill {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 34px;
  padding: 2px 7px;
  border-radius: 6px;
  font-family: var(--exp-mono);
  font-size: 11.5px;
  font-weight: 600;
  background: var(--exp-surface-2);
  border: 1px solid var(--exp-border);
  color: var(--exp-text);
  white-space: nowrap;
}

.exp-copy-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border-radius: 5px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--exp-text-dim);
  cursor: pointer;
  vertical-align: middle;
  transition: color 120ms, background 120ms, border-color 120ms;
}

.exp-copy-btn:hover {
  color: var(--exp-text);
  background: var(--exp-surface-2);
  border-color: var(--exp-border);
}

.exp-copy-btn.copied {
  color: var(--exp-accent-strong);
}

/* Detail KV list */
.exp-kv {
  display: grid;
  grid-template-columns: 180px minmax(0, 1fr);
  row-gap: 12px;
  column-gap: 16px;
  align-items: start;
}

@media (max-width: 680px) {
  .exp-kv { grid-template-columns: 1fr; row-gap: 4px; }
}

.exp-kv-key {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--exp-text-muted);
}

.exp-kv-val {
  min-width: 0;
  word-break: break-all;
}

/* Code & JSON blocks */
.exp-code {
  margin: 0;
  padding: 14px 16px;
  border-radius: 8px;
  background: var(--exp-bg);
  border: 1px solid var(--exp-border);
  font-family: var(--exp-mono);
  font-size: 12.5px;
  line-height: 1.55;
  overflow-x: auto;
  white-space: pre-wrap;
  word-break: break-word;
  max-height: 440px;
}

.exp-code.error {
  border-color: rgba(244, 63, 94, 0.35);
  background: color-mix(in srgb, var(--exp-danger-soft) 50%, var(--exp-bg));
  color: var(--exp-danger);
}

/* Filter bar */
.exp-filters {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.exp-input, .exp-select {
  height: 34px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-bg);
  color: var(--exp-text);
  font-size: 13px;
  outline: none;
}

.exp-input:focus, .exp-select:focus {
  border-color: var(--exp-accent);
}

.exp-btn {
  height: 34px;
  padding: 0 13px;
  border-radius: 7px;
  border: 1px solid var(--exp-border);
  background: var(--exp-surface-2);
  color: var(--exp-text);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  transition: background 120ms, border-color 120ms;
}

.exp-btn:hover:not(:disabled) {
  background: var(--exp-surface-hover);
  border-color: var(--exp-border-strong);
}

.exp-btn.primary {
  background: var(--exp-accent);
  border-color: var(--exp-accent);
  color: #fff;
}

.exp-btn.primary:hover:not(:disabled) {
  background: var(--exp-accent-strong);
}

.exp-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

/* Tabs */
.exp-tabs {
  display: flex;
  align-items: center;
  gap: 4px;
  border-bottom: 1px solid var(--exp-border);
  padding: 0 16px;
}

.exp-tab {
  padding: 11px 14px;
  font-size: 13px;
  font-weight: 500;
  color: var(--exp-text-muted);
  background: transparent;
  border: none;
  border-bottom: 2px solid transparent;
  cursor: pointer;
  margin-bottom: -1px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-tab:hover { color: var(--exp-text); }

.exp-tab.active {
  color: var(--exp-accent-strong);
  border-bottom-color: var(--exp-accent);
}

.exp-tab-count {
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 11px;
  background: var(--exp-surface-2);
  color: var(--exp-text-muted);
}

.exp-empty {
  padding: 36px 20px;
  text-align: center;
  color: var(--exp-text-muted);
  font-size: 13.5px;
}

.exp-banner {
  padding: 14px 16px;
  border-radius: var(--exp-radius);
  border: 1px solid var(--exp-border);
  background: var(--exp-surface);
  display: flex;
  align-items: flex-start;
  gap: 12px;
}

.exp-banner.warn {
  border-color: rgba(245, 158, 11, 0.35);
  background: var(--exp-warn-soft);
}

.exp-banner.error {
  border-color: rgba(244, 63, 94, 0.35);
  background: var(--exp-danger-soft);
}

.exp-footer {
  border-top: 1px solid var(--exp-border);
  padding: 14px 20px;
  color: var(--exp-text-dim);
  font-size: 12px;
}

.exp-footer-inner {
  max-width: 1320px;
  margin: 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.exp-code-preview {
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  display: inline-block;
  vertical-align: bottom;
  color: var(--exp-text-muted);
}

.exp-inline {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.exp-stack {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.exp-pager {
  padding: 12px 16px;
  border-top: 1px solid var(--exp-border);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
`,$f=document.createElement(`style`);$f.textContent=Qf,document.head.appendChild($f);var ep=document.getElementById(`app`);ep&&Ms(()=>B(jf,{}),ep);