// Tests for assets/yaziver.js. No dependencies: run with `node --test tests/js/`.
// The browser's WebSocket is replaced by a scripted fake; signatures are checked with node:crypto.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import crypto from 'node:crypto';

const require = createRequire(import.meta.url);
const YaziVer = require('../../assets/yaziver.js');

// ---- fake WebSocket --------------------------------------------------------------------------

class FakeSocket {
  static all = [];
  // How a new socket behaves: 'hello' | 'refuse' | 'reject-origin' | 'silent', or url => one of them
  static mode = 'hello';
  static helloData = { name: 'YaziVer', version: '0.3.0', origin: 'http://localhost', signatureRequired: false };

  constructor(url) {
    this.url = url;
    this.readyState = 0;
    this.sent = [];
    this.throwOnSend = false;
    FakeSocket.all.push(this);
    const mode = typeof FakeSocket.mode === 'function' ? FakeSocket.mode(url) : FakeSocket.mode;
    queueMicrotask(() => {
      if (mode === 'hello') {
        this.readyState = 1;
        this.push({ event: 'hello', data: FakeSocket.helloData });
      } else if (mode === 'refuse') {
        this.serverClose(1006, '');
      } else if (mode === 'reject-origin') {
        this.serverClose(4003, 'Origin not allowed');
      }
    });
  }

  send(text) {
    if (this.throwOnSend) throw new Error('send failed');
    this.sent.push(text);
  }

  close(code) {
    if (this.readyState === 3) return;
    queueMicrotask(() => this.serverClose(code || 1005, ''));
  }

  // server side
  push(msg) {
    this.onmessage && this.onmessage({ data: typeof msg === 'string' ? msg : JSON.stringify(msg) });
  }

  serverClose(code, reason) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.onclose && this.onclose({ code, reason });
  }

  lastRequest() {
    return JSON.parse(this.sent[this.sent.length - 1]);
  }
}

globalThis.WebSocket = FakeSocket;

function reset(mode = 'hello', helloData = {}) {
  FakeSocket.all = [];
  FakeSocket.mode = mode;
  FakeSocket.helloData = {
    name: 'YaziVer',
    version: '0.3.0',
    origin: 'http://localhost',
    signatureRequired: false,
    ...helloData,
  };
}

const tick = () => new Promise((r) => setImmediate(r)); // not setTimeout: some tests mock it

async function connected(opts) {
  reset();
  const pb = new YaziVer({ url: 'ws://test/ws', ...opts });
  await pb.connect();
  return { pb, ws: FakeSocket.all[0] };
}

// Waits for the client to send its next request and answers it.
async function answer(ws, result, { ok = true, error } = {}) {
  for (let i = 0; i < 50 && ws.sent.length === 0; i++) await tick();
  const req = ws.lastRequest();
  ws.push(ok ? { id: req.id, ok: true, result } : { id: req.id, ok: false, error });
  return req;
}

// ---- connecting ------------------------------------------------------------------------------

test('connect tries each address in order and keeps the first that answers', async () => {
  reset((url) => (url.startsWith('wss:') ? 'refuse' : 'hello'));
  const pb = new YaziVer({ url: ['wss://a/ws', 'ws://b/ws'] });
  const info = await pb.connect();
  assert.deepEqual(FakeSocket.all.map((s) => s.url), ['wss://a/ws', 'ws://b/ws']);
  assert.equal(info.url, 'ws://b/ws');
  assert.equal(pb.info.version, '0.3.0');
  assert.equal(pb.connected, true);
});

test('a refused origin stops the search and says why', async () => {
  reset('reject-origin');
  const pb = new YaziVer({ url: ['wss://a/ws', 'ws://b/ws'] });
  await assert.rejects(pb.connect(), (e) => e instanceof YaziVer.Error && e.code === 'origin_rejected');
  assert.equal(FakeSocket.all.length, 1);
});

test('connecting twice at once opens one socket', async () => {
  reset();
  const pb = new YaziVer({ url: 'ws://a/ws' });
  const [a, b] = await Promise.all([pb.connect(), pb.connect()]);
  assert.equal(a, b);
  assert.equal(FakeSocket.all.length, 1);
  assert.equal(await pb.connect(), a, 'already connected');
});

test('a service that never answers times out', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  reset('silent');
  const pb = new YaziVer({ url: 'ws://a/ws' });
  const p = pb.connect();
  t.mock.timers.tick(5000);
  await assert.rejects(p, { code: 'connect_timeout' });
});

test('check() never throws and reports why YaziVer is unavailable', async () => {
  reset('refuse');
  assert.deepEqual(await YaziVer.check({ url: 'ws://a/ws' }), {
    available: false,
    reason: 'not_running',
    downloadUrl: YaziVer.downloadUrl,
  });
  reset('reject-origin');
  assert.equal((await YaziVer.check({ url: 'ws://a/ws' })).reason, 'origin_rejected');
  reset();
  assert.deepEqual(await YaziVer.check({ url: 'ws://a/ws' }), { available: true, version: '0.3.0' });
});

// ---- requests --------------------------------------------------------------------------------

test('answers are matched to requests by id, in any order', async () => {
  const { pb, ws } = await connected();
  const a = pb.listPrinters();
  const b = pb.getDefaultPrinter();
  await tick();
  const [ra, rb] = ws.sent.map((t) => JSON.parse(t));
  ws.push('not json');
  ws.push({ id: 'unknown', ok: true, result: 1 });
  ws.push({ id: rb.id, ok: true, result: 'Zebra' });
  ws.push({ id: ra.id, ok: true, result: [{ name: 'Zebra' }] });
  assert.deepEqual(await a, [{ name: 'Zebra' }]);
  assert.equal(await b, 'Zebra');
  assert.notEqual(ra.id, rb.id);
  assert.equal(pb._pending.size, 0);
});

test('service errors become YaziVer.Error with the same code', async () => {
  const { pb, ws } = await connected();
  const p = pb.printRaw('Nope', 'x');
  await answer(ws, null, { ok: false, error: { code: 'printer_not_found', message: 'no such printer' } });
  await assert.rejects(p, (e) => {
    assert.ok(e instanceof YaziVer.Error);
    assert.ok(e instanceof Error);
    assert.equal(e.code, 'printer_not_found');
    assert.equal(e.message, 'no such printer');
    assert.equal(e.outcomeUnknown, false, 'the service answered, so nothing is uncertain');
    return true;
  });
});

test('a timed-out print is marked as possibly printed and is forgotten', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pb, ws } = await connected({ timeout: 1000 });
  const job = pb.printRaw('Zebra', '^XA^XZ');
  const list = pb.listPrinters();
  await tick();
  t.mock.timers.tick(1000);
  await assert.rejects(job, (e) => e.code === 'timeout' && e.outcomeUnknown === true);
  await assert.rejects(list, (e) => e.code === 'timeout' && e.outcomeUnknown === false);
  assert.equal(pb._pending.size, 0);
  // A late answer is ignored.
  ws.push({ id: JSON.parse(ws.sent[0]).id, ok: true, result: {} });
});

test('a dropped connection fails every waiting request and emits close', async () => {
  const { pb, ws } = await connected();
  const closes = [];
  pb.on('close', (d) => closes.push(d));
  const job = pb.printPdf('HP', 'JVBERi0=');
  const list = pb.listPrinters();
  await tick();
  ws.serverClose(1012, 'Site settings changed');
  await assert.rejects(job, (e) => e.code === 'disconnected' && e.outcomeUnknown === true);
  await assert.rejects(list, (e) => e.code === 'disconnected' && e.outcomeUnknown === false);
  assert.deepEqual(closes, [{ code: 1012, reason: 'Site settings changed' }]);
  assert.equal(pb.connected, false);
  assert.equal(pb._pending.size, 0);
});

test('the next call reconnects after a drop', async () => {
  const { pb, ws } = await connected();
  ws.serverClose(1006, '');
  const p = pb.listPrinters();
  await tick();
  await tick();
  assert.equal(FakeSocket.all.length, 2);
  await answer(FakeSocket.all[1], []);
  assert.deepEqual(await p, []);
});

test('a send that throws is reported and cleaned up', async () => {
  const { pb, ws } = await connected();
  ws.throwOnSend = true;
  await assert.rejects(pb.listPrinters(), { code: 'disconnected' });
  assert.equal(pb._pending.size, 0);
});

test('on() and off()', async () => {
  const { pb, ws } = await connected();
  const seen = [];
  const fn = (d) => seen.push(d);
  pb.on('notice', fn);
  pb.on('notice', () => {
    throw new Error('a broken listener does not stop the others');
  });
  const log = console.error;
  console.error = () => {};
  try {
    ws.push({ event: 'notice', data: 1 });
    pb.off('notice', fn);
    ws.push({ event: 'notice', data: 2 });
  } finally {
    console.error = log;
  }
  assert.deepEqual(seen, [1]);
});

// ---- data ------------------------------------------------------------------------------------

test('text, charset and binary data are sent the way the service expects', async () => {
  const { pb, ws } = await connected();
  pb.printRaw('Zebra', '^XA^FDŞİĞ^FS^XZ', { copies: 3, jobName: 'Etiket', charset: 'windows-1254' });
  let req = await answer(ws, {});
  assert.equal(req.call, 'print.raw');
  assert.deepEqual(req.params, {
    printer: 'Zebra',
    copies: 3,
    jobName: 'Etiket',
    data: '^XA^FDŞİĞ^FS^XZ',
    encoding: 'plain',
    charset: 'windows-1254',
  });

  const bytes = new Uint8Array(100000).map((_, i) => (i * 7) & 255); // more than one chunk
  for (const data of [bytes, bytes.buffer, new DataView(bytes.buffer), Array.from(bytes.subarray(0, 10))]) {
    ws.sent = [];
    pb.printRaw('Zebra', data);
    req = await answer(ws, {});
    assert.equal(req.params.encoding, 'base64');
    assert.equal(req.params.copies, 1);
    const expected = data instanceof Array ? Buffer.from(data) : Buffer.from(bytes);
    assert.equal(req.params.data, expected.toString('base64'));
  }

  assert.throws(() => pb.printRaw('Zebra', { not: 'bytes' }), { code: 'bad_data' });
});

test('PDFs from a string, bytes, a Blob or a URL', async () => {
  const { pb, ws } = await connected();
  const pdf = Buffer.from('%PDF-1.4\n%Türkçe\n');
  const b64 = pdf.toString('base64');
  for (const input of [b64, new Uint8Array(pdf), new Blob([pdf])]) {
    ws.sent = [];
    pb.printPdf('HP', input, { options: { media: 'A4' } });
    const req = await answer(ws, {});
    assert.equal(req.call, 'print.pdf');
    assert.equal(req.params.data, b64);
    assert.deepEqual(req.params.options, { media: 'A4' });
  }

  const realFetch = globalThis.fetch;
  try {
    globalThis.fetch = async (url, init) => {
      assert.equal(init.credentials, 'same-origin');
      if (url === '/missing.pdf') return { ok: false, status: 404 };
      return { ok: true, arrayBuffer: async () => pdf.buffer.slice(pdf.byteOffset, pdf.byteOffset + pdf.length) };
    };
    await assert.rejects(pb.printPdfUrl('HP', '/missing.pdf'), { code: 'fetch_failed' });
    ws.sent = [];
    pb.printPdfUrl('HP', '/invoice.pdf');
    const req = await answer(ws, {});
    assert.equal(req.params.data, b64);
  } finally {
    globalThis.fetch = realFetch;
  }
});

// ---- signing ---------------------------------------------------------------------------------

function keyPair() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  return { publicKey, sign: (msg) => crypto.sign(null, Buffer.from(msg), privateKey).toString('base64') };
}

test('signed requests: the message format and the bytes sent match', async () => {
  reset('hello', { signatureRequired: true });
  const keys = keyPair();
  const seen = [];
  const pb = new YaziVer({
    url: 'ws://a/ws',
    signer: async (message, request) => {
      seen.push({ message, request });
      return keys.sign(message);
    },
  });
  await pb.connect();
  const ws = FakeSocket.all[0];
  const before = Date.now();
  pb.printRaw('Zebra', '^XA^FDÇağrı "1"\\n^FS^XZ', { copies: 2 });
  const req = await answer(ws, { status: 'sent' });
  const sentText = ws.sent[0];

  const { message, request } = seen[0];
  // The params signed are exactly the params on the wire.
  const paramsOnWire = sentText.slice(sentText.indexOf('"params":') + 9, sentText.indexOf(',"timestamp":'));
  assert.equal(request.params, paramsOnWire);
  assert.equal(request.call, 'print.raw');
  assert.equal(request.id, req.id);
  assert.equal(request.timestamp, req.timestamp);
  assert.ok(req.timestamp >= before && req.timestamp <= Date.now());
  const hash = crypto.createHash('sha256').update(request.params).digest('hex');
  assert.equal(message, `print.raw\n${req.id}\n${req.timestamp}\n${hash}`);
  assert.ok(crypto.verify(null, Buffer.from(message), keys.publicKey, Buffer.from(req.signature, 'base64')));
});

test('signing problems are reported before anything is sent', async () => {
  reset('hello', { signatureRequired: true });
  let pb = new YaziVer({ url: 'ws://a/ws' });
  await assert.rejects(pb.listPrinters(), { code: 'signer_missing' });

  for (const bad of [undefined, '', 42]) {
    reset('hello', { signatureRequired: true });
    pb = new YaziVer({ url: 'ws://a/ws', signer: async () => bad });
    await assert.rejects(pb.listPrinters(), { code: 'signer_failed' });
    assert.equal(FakeSocket.all[0].sent.length, 0);
  }

  reset('hello', { signatureRequired: true });
  pb = new YaziVer({
    url: 'ws://a/ws',
    signer: async () => {
      throw new Error('403 from the signing endpoint');
    },
  });
  await assert.rejects(pb.listPrinters(), /403 from the signing endpoint/);
  assert.equal(pb._pending.size, 0);
});

test('a connection lost while the signer waits does not send or hang', async () => {
  reset('hello', { signatureRequired: true });
  let release;
  const pb = new YaziVer({
    url: 'ws://a/ws',
    signer: () => new Promise((r) => (release = r)),
  });
  await pb.connect();
  const ws = FakeSocket.all[0];
  const p = pb.printRaw('Zebra', 'x');
  while (!release) await tick();
  ws.serverClose(1006, '');
  release('c2lnbmF0dXJl');
  await assert.rejects(p, (e) => e.code === 'disconnected' && e.outcomeUnknown === false);
  assert.equal(ws.sent.length, 0);
  assert.equal(pb._pending.size, 0);
});

// ---- helpers ---------------------------------------------------------------------------------

test('addSiteLink carries only the public key, URL-safe', () => {
  const link = YaziVer.addSiteLink(' ab+c/d== ', { site: 'https://shop.example', port: 9000 });
  assert.equal(link, 'http://localhost:9000/add#site=https%3A%2F%2Fshop.example&key=ab-c_d');
});

test('the version matches package.json', async () => {
  const pkg = require('../../package.json');
  assert.equal(YaziVer.version, pkg.version);
});
