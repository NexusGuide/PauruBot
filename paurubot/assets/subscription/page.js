
document.querySelectorAll('[data-copy]').forEach(function(b){b.addEventListener('click',function(){
var v=b.getAttribute('data-copy');var done=b.getAttribute('data-done');var label=b.textContent;
function ok(){b.textContent=done;setTimeout(function(){b.textContent=label},1600)}
if(navigator.clipboard){navigator.clipboard.writeText(v).then(ok)}else{var t=document.createElement('textarea');
t.value=v;document.body.appendChild(t);t.select();document.execCommand('copy');t.remove();ok()}})});
