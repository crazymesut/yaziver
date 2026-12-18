/*! YaziVer JavaScript client v0.4.0 — MIT
 *
 * Usage:
 *   const pb = new YaziVer({ signer: async (msg) => (await fetch(...)).signature });
 *   await pb.connect();
 *   const printers = await pb.listPrinters();
 *   await pb.printRaw('Zebra', '^XA^FO50,50^A0N,40,40^FDHello^FS^XZ');
 *   await pb.printPdfUrl('HP LaserJet', '/invoices/42.pdf');
 */
(function (global) {
  'use strict';

  var DEFAULT_URLS = [
    'wss://localhost:8181/ws',
    'ws://localhost:8182/ws',
    'ws://127.0.0.1:8182/ws'
  ];

  class YaziVerError extends Error {
    constructor(code, message, outcomeUnknown) {
      super(message);
      this.name = 'YaziVerError';
      this.code = code;
      // True when a print request may or may not have been carried out (the answer was
      // lost to a timeout or a dropped connection). Retrying could print twice: check the
      // printer, or ask the user, before sending it again.
      this.outcomeUnknown = !!outcomeUnknown;
    }
  }

  function isPrint(call) {
    return String(call).indexOf('print.') === 0;
  }

  function toBytes(data) {
    if (data instanceof Uint8Array) return data;
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    if (Array.isArray(data)) return Uint8Array.from(data);
    throw new YaziVerError('bad_data', 'Unsupported data type');
  }

  function bytesToBase64(bytes) {
    var bin = '';
    var CHUNK = 0x8000;
    for (var i = 0; i < bytes.length; i += CHUNK) {
      bin += String.fromCharCode.apply(null, bytes.subarray(i, i + CHUNK));
    }
    return btoa(bin);
  }

  async function sha256Hex(text) {
    var c = global.crypto;
    if (!c || !c.subtle) {
      throw new YaziVerError('insecure_context', 'Signing requires the page to be served over HTTPS (or localhost)');
    }
    var buf = await c.subtle.digest('SHA-256', new TextEncoder().encode(text));
    return Array.from(new Uint8Array(buf), function (b) { return b.toString(16).padStart(2, '0'); }).join('');
  }

  class YaziVer {
    /**
     * @param {object} [opts]
     * @param {string|string[]} [opts.url]  A single URL, or URLs to try in order
     * @param {(message: string, request: {call: string, id: string, timestamp: number, params: string}) => (string|Promise<string>)} [opts.signer]
     *        Returns the signature (base64) of `message`. `request.params` is the exact JSON text
     *        that is sent, so a server can check what it signs (see examples/laravel).
     * @param {number} [opts.timeout]  Request timeout (ms), default 60000
     */
    constructor(opts) {
      opts = opts || {};
      this.urls = Array.isArray(opts.url) ? opts.url : (opts.url ? [opts.url] : DEFAULT_URLS);
      this.signer = opts.signer || null;
      this.timeout = opts.timeout || 60000;
      this.ws = null;
      this.info = null;
      this._pending = new Map();
      this._seq = 0;
      this._listeners = {};
      this._connecting = null;
    }

    on(event, fn) {
      (this._listeners[event] = this._listeners[event] || []).push(fn);
      return this;
    }

    /** Removes a listener added with on(). */
    off(event, fn) {
      var list = this._listeners[event];
      if (list) this._listeners[event] = list.filter(function (f) { return f !== fn; });
      return this;
    }

    _emit(event, data) {
      (this._listeners[event] || []).forEach(function (fn) {
        try { fn(data); } catch (e) { console.error(e); }
      });
    }

    get connected() {
      return !!this.ws && this.ws.readyState === 1;
    }

    /** Connects, trying each URL in order. Resolves with the server's "hello" info. */
    async connect() {
      if (this.connected) return this.info;
      if (this._connecting) return this._connecting;
      var self = this;
      this._connecting = (async function () {
        var lastErr = null;
        for (var i = 0; i < self.urls.length; i++) {
          try {
            return await self._open(self.urls[i]);
          } catch (e) {
            lastErr = e;
            if (e.code === 'origin_rejected') break; // trying another URL will not help
          }
        }
        throw lastErr || new YaziVerError('connect_failed', 'YaziVer may not be running');
      })();
      try {
        return await this._connecting;
      } finally {
        this._connecting = null;
      }
    }

    _open(url) {
      var self = this;
      return new Promise(function (resolve, reject) {
        var settled = false;
        var ws;
        try {
          ws = new WebSocket(url);
        } catch (e) {
          reject(new YaziVerError('connect_failed', String(e)));
          return;
        }
        var timer = setTimeout(function () {
          if (!settled) {
            settled = true;
            try { ws.close(); } catch (e) { /* ignore */ }
            reject(new YaziVerError('connect_timeout', url + ' did not respond'));
          }
        }, 5000);

        ws.onmessage = function (e) {
          var msg;
          try { msg = JSON.parse(e.data); } catch (err) { return; }
          if (msg.event) {
            if (msg.event === 'hello' && !settled) {
              settled = true;
              clearTimeout(timer);
              self.ws = ws;
              self.info = Object.assign({ url: url }, msg.data);
              resolve(self.info);
            }
            self._emit(msg.event, msg.data);
            return;
          }
          var p = self._pending.get(msg.id);
          if (!p) return;
          self._pending.delete(msg.id);
          clearTimeout(p.timer);
          if (msg.ok) p.resolve(msg.result);
          else p.reject(new YaziVerError(msg.error.code, msg.error.message));
        };

        ws.onclose = function (e) {
          clearTimeout(timer);
          if (!settled) {
            settled = true;
            reject(e.code === 4003
              ? new YaziVerError('origin_rejected', e.reason || 'This site is not allowed in YaziVer')
              : new YaziVerError('connect_failed', 'Could not connect to ' + url));
            return;
          }
          if (self.ws === ws) {
            self.ws = null;
            self._pending.forEach(function (p) {
              clearTimeout(p.timer);
              p.reject(new YaziVerError('disconnected', 'Connection closed', isPrint(p.call)));
            });
            self._pending.clear();
            self._emit('close', { code: e.code, reason: e.reason });
          }
        };
        ws.onerror = function () { /* details are handled in onclose */ };
      });
    }

    disconnect() {
      if (this.ws) this.ws.close(1000);
    }

    /** Low-level call. */
    async call(call, params) {
      if (!this.connected) await this.connect();
      params = params || {};
      var id = (++this._seq) + '-' + Math.random().toString(36).slice(2, 8);
      var paramsJson = JSON.stringify(params);
      // The JSON is built by hand so params are sent byte for byte as they were signed.
      var text = '{"id":' + JSON.stringify(id) + ',"call":' + JSON.stringify(call) + ',"params":' + paramsJson;

      if (this.info && this.info.signatureRequired) {
        if (!this.signer) {
          throw new YaziVerError('signer_missing', 'This site requires signatures; pass YaziVer({ signer })');
        }
        var timestamp = Date.now();
        var toSign = [call, id, timestamp, await sha256Hex(paramsJson)].join('\n');
        var signature = await this.signer(toSign, { call: call, id: id, timestamp: timestamp, params: paramsJson });
        if (typeof signature !== 'string' || !signature) {
          throw new YaziVerError('signer_failed', 'The signer did not return a signature');
        }
        text += ',"timestamp":' + timestamp + ',"signature":' + JSON.stringify(signature);
      }
      text += '}';

      // The connection may have closed while the signer was waiting for the server.
      var ws = this.ws;
      if (!ws || ws.readyState !== 1) {
        throw new YaziVerError('disconnected', 'Connection closed before the request was sent');
      }
      var self = this;
      return new Promise(function (resolve, reject) {
        var timer = setTimeout(function () {
          self._pending.delete(id);
          reject(new YaziVerError('timeout', call + ' timed out', isPrint(call)));
        }, self.timeout);
        self._pending.set(id, { resolve: resolve, reject: reject, timer: timer, call: call });
        try {
          ws.send(text);
        } catch (e) {
          clearTimeout(timer);
          self._pending.delete(id);
          reject(new YaziVerError('disconnected', 'Could not send: ' + e));
        }
      });
    }

    getInfo() { return this.call('agent.info'); }
    listPrinters() { return this.call('printers.list'); }
    getDefaultPrinter() { return this.call('printers.default'); }

    /**
     * Sends raw commands (ZPL, EPL, ESC/POS, PCL...).
     * @param {string} printer
     * @param {string|Uint8Array|ArrayBuffer|number[]} data  Text or bytes
     * @param {{copies?: number, jobName?: string, charset?: string}} [opts]
     *        charset: encode the text, e.g. 'windows-1254' (Turkish receipt printers)
     */
    printRaw(printer, data, opts) {
      opts = opts || {};
      var params = { printer: printer, copies: opts.copies || 1, jobName: opts.jobName };
      if (typeof data === 'string') {
        params.data = data;
        params.encoding = 'plain';
        if (opts.charset) params.charset = opts.charset;
      } else {
        params.data = bytesToBase64(toBytes(data));
        params.encoding = 'base64';
      }
      return this.call('print.raw', params);
    }

    /**
     * Prints a PDF.
     * @param {string} printer
     * @param {string|Uint8Array|ArrayBuffer|Blob} pdf  base64 string or binary data
     * @param {{copies?: number, jobName?: string, options?: object}} [opts]
     *        options: CUPS on Linux/macOS (e.g. {media:'A4','fit-to-page':true}),
     *                 SumatraPDF on Windows (e.g. {fit:true, paper:'A4'})
     */
    async printPdf(printer, pdf, opts) {
      opts = opts || {};
      var data;
      if (typeof pdf === 'string') data = pdf;
      else if (typeof Blob !== 'undefined' && pdf instanceof Blob) data = bytesToBase64(new Uint8Array(await pdf.arrayBuffer()));
      else data = bytesToBase64(toBytes(pdf));
      return this.call('print.pdf', {
        printer: printer,
        data: data,
        copies: opts.copies || 1,
        jobName: opts.jobName,
        options: opts.options || {}
      });
    }

    /** Downloads a PDF from the same site (with session cookies) and prints it. */
    async printPdfUrl(printer, url, opts) {
      var res = await fetch(url, { credentials: 'same-origin' });
      if (!res.ok) throw new YaziVerError('fetch_failed', url + ' could not be downloaded (' + res.status + ')');
      return this.printPdf(printer, await res.arrayBuffer(), opts);
    }
  }

  YaziVer.Error = YaziVerError;
  YaziVer.version = '0.4.0';
  YaziVer.downloadUrl = 'https://github.com/crazymesut/yaziver/releases/latest';

  /**
   * Checks whether YaziVer is running on this computer and accepts this site. Never throws.
   * Resolves with { available: true, version } or { available: false, reason, downloadUrl },
   * where reason is 'not_running' (not installed or not started) or 'origin_rejected'.
   */
  YaziVer.check = async function (opts) {
    var pb = new YaziVer(opts);
    try {
      var info = await pb.connect();
      pb.disconnect();
      return { available: true, version: info.version };
    } catch (e) {
      return {
        available: false,
        reason: e.code === 'origin_rejected' ? 'origin_rejected' : 'not_running',
        downloadUrl: YaziVer.downloadUrl
      };
    }
  };

  /**
   * Returns a link that opens YaziVer on the user's computer with the "add site" form
   * filled in. Nothing is added until the user chooses a printer and confirms.
   * @param {string} publicKey  The site's public key (never the private key)
   * @param {{site?: string, port?: number}} [opts]  site: defaults to this page's origin
   */
  YaziVer.addSiteLink = function (publicKey, opts) {
    opts = opts || {};
    var key = String(publicKey).trim().replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    var site = opts.site || global.location.origin;
    return 'http://localhost:' + (opts.port || 8182) + '/add#site=' +
      encodeURIComponent(site) + '&key=' + key;
  };

  if (typeof module !== 'undefined' && module.exports) module.exports = YaziVer;
  global.YaziVer = YaziVer;
})(typeof window !== 'undefined' ? window : globalThis);
