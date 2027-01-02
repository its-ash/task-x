const menu = document.querySelector('.menu')
const nav = document.querySelector('nav')
function toggle(open) {
  nav.classList.toggle('open', open)
  menu.setAttribute('aria-expanded', open)
  menu.textContent = open ? 'Close' : 'Menu'
}
menu.onclick = () => toggle(!nav.classList.contains('open'))
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && nav.classList.contains('open')) {
    toggle(false)
    menu.focus()
  }
})
document.addEventListener('click', event => {
  if (!event.target.closest('header')) toggle(false)
})
const filters = document.querySelectorAll('.filters button')
for (const button of filters) {
  button.onclick = () => {
    for (const other of filters) other.setAttribute('aria-pressed', other === button)
    for (const project of document.querySelectorAll('[data-category]')) {
      project.hidden = button.textContent !== 'All' && project.dataset.category !== button.textContent
    }
  }
}
const form = document.querySelector('form')
if (form) {
  const {service, message} = form.elements
  const selected = new URLSearchParams(location.search).get('service')
  if ([...service.options].some(option => option.value === selected)) service.value = selected
  message.oninput = () => message.setCustomValidity(message.value.trim().length < 10 ? 'Enter at least 10 characters.' : '')
  form.onsubmit = async event => {
    event.preventDefault()
    const button = form.querySelector('button')
    const status = form.querySelector('[role=status]')
    button.disabled = true
    status.textContent = 'Sending…'
    try {
      const response = await fetch(form.action, {
        method: 'POST',
        body: new URLSearchParams(new FormData(form)),
        signal: AbortSignal.timeout(15000)
      })
      if (response.status !== 201) throw Error()
      form.reset()
      status.textContent = 'Thanks for getting in touch. Your message has been received.'
    } catch {
      status.textContent = 'We could not confirm delivery. Please check your details and try again.'
    } finally {
      button.disabled = false
    }
  }
}
