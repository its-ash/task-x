import assert from 'node:assert/strict';
import type { AddressInfo } from 'node:net';
import test from 'node:test';
import WebSocket from 'ws';
import { createRelayServer } from '../server.js';

function nextMsg(ws: WebSocket): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    const onMsg = (raw: WebSocket.RawData) => {
      cleanup();
      resolve(JSON.parse(raw.toString('utf8')));
    };
    const onErr = (err: Error) => {
      cleanup();
      reject(err);
    };
    const cleanup = () => {
      ws.off('message', onMsg);
      ws.off('error', onErr);
    };
    ws.on('message', onMsg);
    ws.on('error', onErr);
  });
}

test('pairing, multi-window sessions, subscribe, cmd routing, notifications, and revoke', async () => {
  const relay = createRelayServer({ dbPath: ':memory:' });
  await new Promise<void>((r) => relay.server.listen(0, '127.0.0.1', r));
  const { port } = relay.server.address() as AddressInfo;
  const base = `http://127.0.0.1:${port}`;
  const wsUrl = `ws://127.0.0.1:${port}/ws`;

  try {
    // 1. Register machine & create pairing code
    const regRes = await fetch(`${base}/api/machine/register`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name: 'MacBook Pro' }),
    });
    assert.equal(regRes.status, 201);
    const machine = (await regRes.json()) as { token: string; deviceId: string; groupId: string };

    const pairRes = await fetch(`${base}/api/pair/create`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${machine.token}` },
    });
    assert.equal(pairRes.status, 201);
    const pair = (await pairRes.json()) as { code: string; expiresAt: number };
    assert.equal(pair.code.length, 6);

    // 2. Claim pairing code from mobile
    const claimRes = await fetch(`${base}/api/pair/claim`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ code: pair.code, deviceName: 'Pixel 9' }),
    });
    assert.equal(claimRes.status, 201);
    const mobile = (await claimRes.json()) as { token: string; deviceId: string; groupId: string };
    assert.equal(mobile.groupId, machine.groupId);

    // Reusing code must fail
    const reuseRes = await fetch(`${base}/api/pair/claim`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ code: pair.code, deviceName: 'Other' }),
    });
    assert.equal(reuseRes.status, 400);

    // 3. Connect 2 VS Code windows with same machine token
    const w1 = new WebSocket(wsUrl, { headers: { Authorization: `Bearer ${machine.token}` } });
    const w2 = new WebSocket(wsUrl, { headers: { Authorization: `Bearer ${machine.token}` } });
    await Promise.all([new Promise((r) => w1.once('open', r)), new Promise((r) => w2.once('open', r))]);
    w1.send(JSON.stringify({ type: 'hello', role: 'window', windowId: 'win-1', workspaceName: 'agent' }));
    w2.send(JSON.stringify({ type: 'hello', role: 'window', windowId: 'win-2', workspaceName: 'theme' }));
    assert.equal((await nextMsg(w1)).type, 'ready');
    assert.equal((await nextMsg(w2)).type, 'ready');

    // 4. Connect mobile and verify both windows appear
    const mob = new WebSocket(wsUrl, { headers: { Authorization: `Bearer ${mobile.token}` } });
    await new Promise((r) => mob.once('open', r));
    mob.send(JSON.stringify({ type: 'hello', role: 'mobile' }));
    const ready = await nextMsg(mob);
    assert.equal(ready.type, 'ready');
    assert.equal((ready.sessions as unknown[]).length, 2);

    // 5. Subscribe to win-1 & receive snapshot
    const subP = nextMsg(w1);
    mob.send(JSON.stringify({ type: 'subscribe', windowId: 'win-1' }));
    // drain mobilesOnline on w1 if it arrived first
    let w1Msg = await subP;
    if (w1Msg.type === 'mobilesOnline') w1Msg = await nextMsg(w1);
    assert.equal(w1Msg.type, 'subscribe');

    const snapP = nextMsg(mob);
    w1.send(JSON.stringify({ type: 'snapshot', mobileId: w1Msg.mobileId, tabId: 't1', items: [{ kind: 'user', text: 'hi' }] }));
    const snap = await snapP;
    assert.equal(snap.type, 'snapshot');
    assert.equal(snap.windowId, 'win-1');

    // 6. Send command from mobile -> win-1
    const cmdP = nextMsg(w1);
    mob.send(JSON.stringify({ type: 'cmd', windowId: 'win-1', action: 'send', payload: { text: 'run tests' } }));
    const cmd = await cmdP;
    assert.equal(cmd.type, 'cmd');
    assert.equal(cmd.action, 'send');

    // 7. Notification from win-1 -> mobile
    const notifP = nextMsg(mob);
    w1.send(JSON.stringify({ type: 'notify', kind: 'approval', title: 'Approve bash', body: 'npm test', tabId: 't1' }));
    const notif = await notifP;
    assert.equal(notif.type, 'notify');

    // 8. Revoke mobile device -> socket closes
    const closeP = new Promise<number>((r) => mob.once('close', (code) => r(code)));
    const revRes = await fetch(`${base}/api/devices/${mobile.deviceId}/revoke`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${machine.token}` },
    });
    assert.equal(revRes.status, 200);
    assert.equal(await closeP, 4003);

    w1.close();
    w2.close();
  } finally {
    await relay.close();
  }
});
