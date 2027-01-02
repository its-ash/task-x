import {createServer} from 'node:http'
import {readFile, appendFile} from 'node:fs/promises'
import {extname} from 'node:path'

const types = {'.html':'text/html; charset=utf-8','.css':'text/css','.js':'text/javascript','.woff2':'font/woff2','.png':'image/png','.svg':'image/svg+xml','.txt':'text/plain'}
export async function submit(body, file = 'inquiries.jsonl') {
  const fields = new URLSearchParams(body)
  const [name,email,service,message] = ['name','email','service','message'].map(key => fields.get(key)?.trim() || '')
  if (!name || name.length > 100 || email.length > 254 || !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email)
    || !['Not sure yet','Brand identity','Web design','Digital products'].includes(service)
    || message.length < 10 || message.length > 3000) return 400
  await appendFile(file, JSON.stringify({date:new Date(),name,email,service,message})+'\n',{mode:0o600})
  return 201
}
if (import.meta.main) createServer(async (req,res) => {
  res.setHeader('X-Content-Type-Options','nosniff')
  res.setHeader('Content-Security-Policy',"default-src 'self'; frame-ancestors 'none'; form-action 'self'; base-uri 'none'")
  const end = (code,data) => res.writeHead(code).end(data)
  try {
    const path = req.url.split('?')[0]
    if (req.method === 'POST' && path === '/inquiries') {
      if (req.headers['sec-fetch-site'] === 'cross-site') return end(403)
      if (req.headers['content-type']?.split(';')[0] !== 'application/x-www-form-urlencoded') return end(415)
      let body = ''
      req.setEncoding('utf8')
      for await (const chunk of req) {
        body += chunk
        if (body.length > 50000) return end(413)
      }
      const code = await submit(body)
      return end(code, code === 201 ? 'Message received.' : 'Please check your details.')
    }
    if (!['GET','HEAD'].includes(req.method)) return end(405)
    const file = path === '/' ? '/index.html' : path
    const type = types[extname(file)]
    if (!type || !/^\/[\w-]+\.\w+$/.test(file)) return end(404)
    const data = await readFile('public'+file)
    res.setHeader('Content-Type',type)
    end(200,data)
  } catch (error) {
    end(error.code === 'ENOENT' ? 404 : 500)
  }
}).listen(Number(process.env.PORT || 3000))
