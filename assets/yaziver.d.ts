declare class YaziVer {
  constructor(opts?: YaziVer.ClientOptions);
  /** The error class of every rejection from this client. */
  static Error: {
    new (code: string, message: string, outcomeUnknown?: boolean): YaziVer.YaziVerError;
    readonly prototype: YaziVer.YaziVerError;
  };
  static version: string;
  static downloadUrl: string;
  /** Checks whether YaziVer is running on this computer and accepts this site. Never throws. */
  static check(opts?: YaziVer.ClientOptions): Promise<YaziVer.Availability>;
  /** A link that opens YaziVer with the "add site" form filled in. The user still has to confirm. */
  static addSiteLink(publicKey: string, opts?: { site?: string; port?: number }): string;
  readonly connected: boolean;
  /** What the service said when the connection opened; null before connect(). */
  readonly info: YaziVer.ConnectionInfo | null;
  connect(): Promise<YaziVer.ConnectionInfo>;
  disconnect(): void;
  /** Listens for events from the service ("hello", "close", ...). */
  on(event: string, fn: (data: any) => void): this;
  /** Removes a listener added with on(). */
  off(event: string, fn: (data: any) => void): this;
  call(call: string, params?: object): Promise<any>;
  getInfo(): Promise<{ name: string; version: string; os: string; arch: string }>;
  listPrinters(): Promise<YaziVer.Printer[]>;
  getDefaultPrinter(): Promise<string | null>;
  printRaw(printer: string, data: string | YaziVer.Bytes, opts?: YaziVer.JobOptions & { charset?: string }): Promise<YaziVer.JobResult>;
  printPdf(
    printer: string,
    pdf: string | Blob | YaziVer.Bytes,
    opts?: YaziVer.JobOptions & { options?: Record<string, string | number | boolean> },
  ): Promise<YaziVer.JobResult>;
  printPdfUrl(
    printer: string,
    url: string,
    opts?: YaziVer.JobOptions & { options?: Record<string, string | number | boolean> },
  ): Promise<YaziVer.JobResult>;
}

declare namespace YaziVer {
  export interface Printer {
    name: string;
    kind: 'system' | 'network' | 'alias';
    isDefault: boolean;
    address?: string;
  }

  export interface JobResult {
    printer: string;
    bytes: number;
    copies: number;
    jobId?: string;
    /**
     * 'queued': the system print queue accepted the job. 'sent': every byte reached a network
     * printer. Neither means the printer has finished printing.
     */
    status: 'queued' | 'sent';
  }

  export interface JobOptions {
    copies?: number;
    jobName?: string;
  }

  export interface ClientOptions {
    url?: string | string[];
    /**
     * Returns the base64 Ed25519 signature of `message`. `request.params` is the exact JSON
     * that is sent, so a server can decide whether to sign it.
     */
    signer?: (message: string, request: SignRequest) => string | Promise<string>;
    timeout?: number;
  }

  export interface SignRequest {
    call: string;
    id: string;
    timestamp: number;
    params: string;
  }

  /** Use `e instanceof YaziVer.Error` to recognise it. */
  export interface YaziVerError extends Error {
    /** e.g. 'printer_not_found', 'timeout', 'disconnected', 'origin_rejected', 'bad_signature' */
    code: string;
    /**
     * True when a print request may or may not have been carried out (timeout or dropped
     * connection). Retrying could print twice.
     */
    outcomeUnknown: boolean;
  }

  export interface ConnectionInfo {
    name: string;
    version: string;
    origin: string;
    signatureRequired: boolean;
    url: string;
  }

  export type Availability =
    | { available: true; version: string }
    | { available: false; reason: 'not_running' | 'origin_rejected'; downloadUrl: string };

  type Bytes = Uint8Array | ArrayBuffer | number[];
}

export = YaziVer;
export as namespace YaziVer;
