{{-- Using YaziVer on a Laravel page.
     Copy yaziver.js to public/js/. --}}
<meta name="csrf-token" content="{{ csrf_token() }}">
<script src="{{ asset('js/yaziver.js') }}"></script>
<script>
  const yaziVer = new YaziVer({
    // The server checks the request and signs it; the private key never reaches the page.
    signer: async (message, request) => {
      const res = await fetch('/yaziver/sign', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'Accept': 'application/json',
          'X-CSRF-TOKEN': document.querySelector('meta[name="csrf-token"]').content,
        },
        body: JSON.stringify(request),
      });
      if (!res.ok) throw new Error('Could not get a signature: ' + res.status);
      return (await res.json()).signature;
    },
  });

  // Example: shipping label (ZPL)
  async function printShippingLabel(order) {
    const zpl = `^XA^CI28
^FO40,40^A0N,40,40^FD${order.customer}^FS
^FO40,100^BY2^BCN,80,Y,N,N^FD${order.tracking}^FS
^XZ`;
    await yaziVer.printRaw('Warehouse-Zebra', zpl, { jobName: 'Order ' + order.id });
  }

  // Example: invoice PDF
  async function printInvoice(id) {
    await yaziVer.printPdfUrl('HP LaserJet', `/invoices/${id}/pdf`, { options: { media: 'A4' } });
  }

  // Example: listing printers
  yaziVer.listPrinters().then((list) => console.table(list)).catch((e) => {
    // e.code: connect_failed (service not running), origin_rejected (site not added) ...
    console.warn('YaziVer:', e.code, e.message);
  });
</script>
