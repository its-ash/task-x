module.exports = {
  apps: [
    {
      name: 'task-x-relay',
      script: './target/release/task-x-relay',
      cwd: __dirname,
      instances: 1,
      exec_mode: 'fork',
      autorestart: true,
      watch: false,
      max_memory_restart: '256M',
      env: {
        RUST_LOG: 'info',
        PORT: '9790',
        HOST: '127.0.0.1',
        STATIC_DIR: './public',
      },
      env_production: {
        RUST_LOG: 'info',
        PORT: '9790',
        HOST: '127.0.0.1',
        STATIC_DIR: './public',
      },
    },
  ],
};
