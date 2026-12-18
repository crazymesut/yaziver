// Compile-only check of assets/yaziver.d.ts: `npx -p typescript tsc -p tests/js`.
// Every line must type-check; the @ts-expect-error lines must not.
import YaziVer = require('../../assets/yaziver');

async function main(): Promise<void> {
  const pb = new YaziVer({
    url: ['wss://localhost:8181/ws', 'ws://localhost:8182/ws'],
    timeout: 30000,
    signer: async (message: string, request: YaziVer.SignRequest) => {
      const res = await fetch('/yaziver/sign', { method: 'POST', body: JSON.stringify(request) });
      return ((await res.json()) as { signature: string }).signature + message.slice(0, 0);
    },
  });
  new YaziVer({ signer: (message) => message }); // a synchronous signer is fine too

  const info: YaziVer.ConnectionInfo = await pb.connect();
  const sig: boolean = info.signatureRequired;
  const current: YaziVer.ConnectionInfo | null = pb.info;
  const printers: YaziVer.Printer[] = await pb.listPrinters();
  const def: string | null = await pb.getDefaultPrinter();
  const job: YaziVer.JobResult = await pb.printRaw(printers[0].name, '^XA^XZ', { copies: 2, charset: 'windows-1254' });
  const status: 'queued' | 'sent' = job.status;
  await pb.printRaw('Zebra', new Uint8Array([0x1b, 0x40]));
  await pb.printPdf('HP', new Blob(['%PDF']), { options: { media: 'A4', 'fit-to-page': true } });
  await pb.printPdfUrl('HP', '/invoice.pdf');

  const onClose = (data: { code: number; reason: string }) => console.log(data.code);
  pb.on('close', onClose).off('close', onClose);

  try {
    await pb.printRaw('Zebra', 'x');
  } catch (e) {
    if (e instanceof YaziVer.Error) {
      const code: string = e.code;
      const unknown: boolean = e.outcomeUnknown;
      console.log(code, unknown, e.message);
    }
  }

  const a = await YaziVer.check();
  if (a.available) console.log(a.version);
  else console.log(a.reason, a.downloadUrl);
  console.log(YaziVer.addSiteLink('key', { site: 'https://example.com' }), YaziVer.version, sig, current, def, status);

  // @ts-expect-error copies must be a number
  await pb.printRaw('Zebra', 'x', { copies: '2' });
  // @ts-expect-error status is read-only information, not an arbitrary string
  const wrong: 'printed' = job.status;
  console.log(wrong);
}

void main;
