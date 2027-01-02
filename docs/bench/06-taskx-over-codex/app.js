const menu=document.querySelector('.menu')
function toggle(){
 const open=document.querySelector('#links').classList.toggle('open')
 menu.setAttribute('aria-expanded',open)
 menu.textContent=open?'Close':'Menu'
 if(open)document.querySelector('nav a').focus()
}
menu.onclick=toggle
document.addEventListener('keydown',e=>{
 if(e.key==='Escape'&&menu.textContent==='Close'){toggle();menu.focus()}
})
let slide=0
document.querySelectorAll('.controls button').forEach((button,i)=>button.onclick=()=>{
 slide=(slide+(i?1:2))%3
 const art=document.querySelector('.art')
 art.src='assets/'+slide+'.webp'
 art.alt=['Orange knot','Blue loop','Graphite infinity sculpture'][slide]
 art.replaceWith(art.cloneNode())
 document.querySelector('output').innerHTML='0'+(slide+1)+' <u>/</u> 03'
})
const filters=document.querySelectorAll('.filters button')
filters.forEach((button,i)=>button.onclick=()=>{
 filters.forEach(el=>el.setAttribute('aria-pressed',el===button))
 document.querySelectorAll('[data-category]').forEach(card=>card.hidden=i!==0&&card.dataset.category!==button.textContent)
})
const form=document.querySelector('form')
if(form)form.onsubmit=async e=>{
 e.preventDefault()
 const status=form.querySelector('p'),button=form.querySelector('button')
 const data=Object.fromEntries(new FormData(form))
 if(data.message.trim().length<10){
 status.textContent='Enter at least 10 characters in project details.'
 form.elements.message.focus()
 return
 }
 button.disabled=true
 status.textContent='Sending…'
 try{
 const res=await fetch('/inquiries',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(data)})
 if(!res.ok)throw Error()
 form.reset()
 status.textContent='Thank you. We received your inquiry.'
 }catch{status.textContent='Could not send your inquiry. Check your details and try again.'}
 finally{button.disabled=false}
}
