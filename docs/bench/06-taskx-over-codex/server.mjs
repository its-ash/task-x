import {createServer} from 'node:http'
import {appendFile,readFile} from 'node:fs/promises'
import {extname} from 'node:path'
const types={'.html':'text/html','.css':'text/css','.js':'text/javascript','.webp':'image/webp','.svg':'image/svg+xml'}
createServer(async(req,res)=>{
 const end=(status,data='')=>res.writeHead(status).end(data)
 try{
 const path=req.url.split('?')[0]
 if(req.method==='POST'&&path==='/inquiries'){
 if(req.headers['content-type']!=='application/json')return end(415)
 let raw=''
 for await(const chunk of req.setEncoding('utf8')){
 raw+=chunk
 if(raw.length>20000)return end(413)
 }
 let data
 try{data=JSON.parse(raw)}catch{return end(400)}
 const [name,email,message]=['name','email','message'].map(key=>typeof data?.[key]==='string'?data[key].trim():'')
 if(!name||name.length>100||email.length>254||!/^\S+@[^@\s]+\.\w+$/.test(email)||email.split('@').length!==2||message.length<10||message.length>3000)return end(400)
 await appendFile('inquiries.ndjson',JSON.stringify({name,email,message,date:new Date()})+'\n',{mode:0o600})
 return end(201)
 }
 const file=path==='/'?'index.html':path.slice(1)
 if(!/^(?:(?:index|about|services|portfolio|contact)\.html|style\.css|app\.js|assets\/\w+\.(?:svg|webp))$/.test(file))return end(404)
 const body=await readFile(file)
 res.setHeader('Content-Type',types[extname(file)])
 end(200,body)
 }catch(e){end(e.code==='ENOENT'?404:500)}
}).listen(process.env.PORT||3000)
