/**
 * YaziVer - framework-free ES module example (Vite, webpack, etc.).
 * Put yaziver.js (from assets/) next to this file.
 *
 *   import { listPrinters, printLabel, printPdf } from './print.js';
 */
import './yaziver.js'; // registers window.YaziVer

// Only needed for sites with a key. Point it at your own signing endpoint, which should
// check the request (who is asking, which printer) before signing it: see examples/laravel.
async function signer(message, request) {
  const res = await fetch('/yaziver/sign', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Accept: 'application/json',
      'X-CSRF-TOKEN': document.querySelector('meta[name=csrf-token]')?.content ?? '',
    },
    body: JSON.stringify(request),
  });
  if (!res.ok) throw new Error('Could not get a signature');
  return (await res.json()).signature;
}

// One client, one connection, shared by the whole app.
export const pb = new window.YaziVer({ signer });

export const listPrinters = () => pb.listPrinters();

export const printLabel = (printer, zpl, copies = 1) =>
  pb.printRaw(printer, zpl, { copies });

export const printReceipt = (printer, text) =>
  pb.printRaw(printer, text, { charset: 'windows-1254' });

export const printPdf = (printer, fileOrBlob) => pb.printPdf(printer, fileOrBlob);

export const printPdfUrl = (printer, url) => pb.printPdfUrl(printer, url);
