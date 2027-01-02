import {writeFileSync} from 'node:fs'
const pages=['Home','About','Services','Portfolio','Contact']
const url=p=>p==='Home'?'index.html':p.toLowerCase()+'.html'
const nav=active=>pages.map(p=>`<a href="${url(p)}" ${active===p?'aria-current="page"':''}>${p}</a>`).join('')
const logo='<a class="logo" href="index.html"><i></i>Nova Studio</a>'
const arrow='<svg aria-hidden="true" width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M5 19 19 5M5 5h14v14"/></svg>'
const link=(text,page='Contact',style='')=>`<a class="btn ${style}" href="${url(page)}">${text} ${arrow}</a>`
const intro=(tag,title,desc)=>`<div class="intro"><small>${tag}</small><h1>${title}<em>.</em></h1><p>${desc}</p></div>`
const services=[
['Brand identity','From positioning and naming to a logo, typography and guidelines your team can use.','$4,500','2–4','M12 2 22 20H2Z M2 4h20L12 22Z'],
['Web design','Responsive websites with clear content, accessible layouts and a custom CMS.','$7,500','4–8','M2 4h20v16H2ZM2 9h20M9 9v11'],
['Digital products','User research, interactive prototypes and design systems for web and mobile apps.','$6,000','3–6','M12 2 22 8 12 14 2 8ZM2 12l10 6 10-6M2 16l10 6 10-6']]
const cards=(full=false)=>`<div class="cards">${services.map(([name,desc,price,time,path])=>`<article><svg width="42" height="42" viewBox="0 0 24 24" stroke="var(--orange)" stroke-width="1.4" fill="none" aria-hidden="true"><path d="${path}"/></svg><h3>${name}</h3><p>${desc}</p>${full?`<strong>From ${price} USD</strong> · ${time} weeks<a class="more" href="contact.html?service=${encodeURIComponent(name)}">Discuss a project ${arrow}</a>`:''}</article>`).join('')}</div>`
const work=[
['Forma','Brand identity','A modular identity and packaging system for a Copenhagen furniture maker.'],
['Orbit','Digital products','A personal finance dashboard that helps freelancers plan for uneven income.'],
['Strata','Web design','An online exhibition space for a London architecture practice.'],
['Pulse','Brand identity','A kinetic wordmark and campaign graphics for a running club.'],
['Mono','Digital products','A distraction-free mobile player for independent radio.'],
['Field','Web design','A seasonal storefront for a small-batch tea company.']]
const gallery=(count=6)=>`<div class="gallery">${work.slice(0,count).map(([name,cat,desc],i)=>`<article data-category="${cat}"><div class="art a${i}" aria-hidden="true"><b>${['Forma®','◒ Orbit','STRATA','PULSE','◉ mono','Field.'][i]}</b></div><h3>${name}</h3><small>${cat}</small><p>${desc}</p></article>`).join('')}</div>`
const section=(title,page,body)=>`<section><div class="row"><h2>${title}</h2>${link('All '+page.toLowerCase(),page,'plain')}</div>${body}</section>`
const home=`<div class="hero"><div><small>Independent digital agency</small><h1>Design that<br>moves brands<em>.</em></h1><p>Nova Studio builds distinctive brands, websites, and digital products for ambitious companies.</p><div class="actions">${link('View our work','Portfolio','orange')}${link('Get in touch','Contact','outline')}</div></div><figure><img src="knot.png" alt="" fetchpriority="high"></figure></div>
<div class="clients"><span>Trusted by<br>leading teams</span><b><i></i>Layers</b><b>⚡ Bolt</b><b>◒ Orbit</b><b>Quotient</b><b>◈ Sisyphus</b></div>
${section('Our services','Services',cards())}${section('Featured projects','Portfolio',gallery(2)).replace('All portfolio','View portfolio')}`
const about=intro('About Nova','Small by design','We’re a London-based team of designers and developers. Since 2018, we’ve worked directly with founders and in-house teams, from the first sketch to launch.')+`
<section class="split"><h2>Our mission</h2><p>We help people understand what makes a company different, from the first time they see its name to the hundredth time they use its product.</p></section>
<section><h2>Our values</h2><div class="cards">${[['Clarity','We start by asking what the audience needs to know and what they should be able to do.'],['Collaboration','Clients see work in progress every week and make decisions alongside the people building it.'],['Inclusion','We check contrast, keyboard navigation and small screens from the first prototype.']].map(([t,d])=>`<article><h3>${t}</h3><p>${d}</p></article>`).join('')}</div></section>
<section><h2>Meet the team</h2>${[['Maya Chen','Creative director'],['Theo Ellis','Product designer'],['Amara Okafor','Lead developer']].map(([n,r])=>`<div class="row person"><h3>${n}</h3><p>${r}</p></div>`).join('')}</section>`
const contact=intro('Contact','Let’s talk','Tell us about your project. We typically reply within two business days.')+`
<section class="split"><form method="post" action="/inquiries">
<label>Your name<input name="name" autocomplete="name" required maxlength="100" pattern=".*\\S.*"></label>
<label>Email address<input name="email" type="email" autocomplete="email" required maxlength="254" pattern="[^@ ]+@[^@ ]+\\.[^@ ]+"></label>
<label>Service<select name="service">${['Not sure yet',...services.map(s=>s[0])].map(s=>`<option>${s}</option>`).join('')}</select></label>
<label>Project details<textarea name="message" required rows="5" maxlength="3000" minlength="10"></textarea></label>
<button class="btn orange">Send message ${arrow}</button><p role="status"></p></form>
<aside><h3>Contact details</h3><p><a href="mailto:hello@novastudio.example">hello@novastudio.example</a><br><a href="tel:+442079460182">+44 20 7946 0182</a></p><h3>London studio</h3><p>86–90 Paul Street<br>London EC2A 4NE, UK</p><a class="more" href="https://www.google.com/maps/search/?api=1&query=86-90+Paul+Street+London+EC2A+4NE">Get directions ${arrow}</a></aside></section>`
const contents=[home,about,intro('Services','What we do','Choose a single service or combine them. We agree on a fixed fee and timeline before work begins.')+cards(true),intro('Portfolio','Selected work','A collection of identities, websites and products built with our clients.')+`<div class="filters">${['All',...services.map(s=>s[0])].map((s,i)=>`<button aria-pressed="${!i}">${s}</button>`).join('')}</div>`+gallery(),contact]
pages.forEach((p,i)=>writeFileSync('public/'+url(p),`<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${p} — Nova Studio</title><link rel="icon" href="sparkles.svg"><link rel="preload" href="geist.woff2" as="font" type="font/woff2" crossorigin><link rel="stylesheet" href="style.css"><script src="site.js" defer></script></head>
<body><a class="skip" href="#main">Skip to content</a><header><div class="wrap row">${logo}<nav id="nav">${nav(p)}</nav>${link('Let’s talk')}<button class="menu" aria-expanded="false" aria-controls="nav">Menu</button></div></header>
<main class="wrap" id="main">${contents[i]}${i===4?'':`<section class="row cta"><h2>Have a project in mind?</h2>${link('Let’s talk','Contact','orange')}</section>`}</main>
<footer><div class="wrap row">${logo}<div>${nav()}</div><span>© 2027 Nova Studio</span></div></footer></body></html>`))
