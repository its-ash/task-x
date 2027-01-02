module.exports = {
  apps: [
    {
      name: 'cortex-relay',
      script: './target/release/cortex-relay',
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
        RELAY_TRUST_PROXY: '1',
      },
      env_production: {
        RUST_LOG: 'info',
        PORT: '9790',
        HOST: '127.0.0.1',
        STATIC_DIR: './public',
        RELAY_TRUST_PROXY: '1',
      },
    },
  ],
};
