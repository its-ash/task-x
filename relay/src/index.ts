import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRelayServer } from './server.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const port = Number(process.env.PORT || 9790);
const host = process.env.HOST || '127.0.0.1';
const dataDir = process.env.DATA_DIR || path.resolve(__dirname, '..', 'data');
const dbPath = path.join(dataDir, 'relay.sqlite');

const relay = createRelayServer({ dbPath });

relay.server.listen(port, host, () => {
  console.log(`task-x-relay listening on http://${host}:${port} (db: ${dbPath})`);
});

const shutdown = async () => {
  await relay.close();
  process.exit(0);
};

process.on('SIGINT', () => void shutdown());
process.on('SIGTERM', () => void shutdown());
