import { buildApp } from './app.js';
import { openFromEnv } from './db/db.js';
import { migrate } from './db/migrate.js';
import { seedAll } from './db/seed.js';
import { taskNotifier } from './modules/tasks.js';
import { OutboxRelay } from './platform/outbox.js';

const PORT = Number(process.env.PORT ?? 4310);
// Default to loopback. Binding to the hospital LAN requires TLS termination in front of the API (see docs).
const HOST = process.env.HOST ?? '127.0.0.1';

async function main() {
  const db = await openFromEnv();
  console.log(`[mohan-api] database: ${db.kind}${db.kind === 'pglite' ? ' (DEVELOPMENT ONLY — embedded PostgreSQL/WASM)' : ''}`);
  await migrate(db, m => console.log(`[mohan-api] migration ${m}`));
  if (db.kind === 'pglite' || process.env.MOHAN_SEED === '1') {
    await seedAll(db);
    console.log('[mohan-api] synthetic seed data ensured');
  }
  const app = await buildApp({ db }, { logger: true });
  const relay = new OutboxRelay(db, [taskNotifier]);
  relay.start(1000);

  const shutdown = async () => {
    relay.stop();
    await app.close();
    await db.close();
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);

  await app.listen({ port: PORT, host: HOST });
}

main().catch(err => {
  console.error('[mohan-api] failed to start', err);
  process.exit(1);
});
