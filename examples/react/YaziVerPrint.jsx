/**
 * YaziVer - React example.
 * Put yaziver.js (from assets/) next to this file, then use <YaziVerPrint />.
 * For a signed site, pass a signer defined outside render: <YaziVerPrint signer={mySigner} />
 * Next.js: load it client-side only (dynamic import with ssr: false).
 */
import { useEffect, useRef, useState } from 'react';
import './yaziver.js'; // registers window.YaziVer

export default function YaziVerPrint({ signer }) {
  const client = useRef(null);
  const [printers, setPrinters] = useState([]);
  const [printer, setPrinter] = useState('');
  const [status, setStatus] = useState('Connecting...');

  useEffect(() => {
    let active = true;
    const pb = new window.YaziVer({ signer });
    client.current = pb;

    pb.listPrinters()
      .then((list) => {
        if (!active) return pb.disconnect();
        setPrinters(list);
        setPrinter((list.find((p) => p.isDefault) ?? list[0])?.name ?? '');
        setStatus('Ready');
      })
      .catch((e) => active && setStatus(`${e.code || 'error'}: ${e.message}`));

    return () => {
      active = false;
      pb.disconnect();
    };
  }, [signer]);

  async function run(task, done) {
    try {
      await task(client.current);
      setStatus(done);
    } catch (e) {
      setStatus(`${e.code || 'error'}: ${e.message}`);
    }
  }

  function printPdf(event) {
    const file = event.target.files[0];
    if (file) run((pb) => pb.printPdf(printer, file), 'PDF sent');
    event.target.value = '';
  }

  return (
    <div>
      <select value={printer} onChange={(e) => setPrinter(e.target.value)}>
        {printers.map((p) => (
          <option key={p.name}>{p.name}</option>
        ))}
      </select>
      <button
        disabled={!printer}
        onClick={() =>
          run((pb) => pb.printRaw(printer, '^XA^FO50,50^A0N,40,40^FDYaziVer^FS^XZ'), 'Label sent')
        }
      >
        Print label (ZPL)
      </button>
      <label>
        PDF: <input type="file" accept="application/pdf" disabled={!printer} onChange={printPdf} />
      </label>
      <p>{status}</p>
    </div>
  );
}
