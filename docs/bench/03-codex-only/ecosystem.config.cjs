module.exports = {apps:[{
  name:'nova-studio',script:'server.mjs',args:'',cwd:__dirname,instances:1,exec_mode:'fork',
  autorestart:true,watch:false,max_memory_restart:'512M',
  env:{NODE_ENV:'development',PORT:3000},env_production:{NODE_ENV:'production',PORT:3000}
}]}
