declare class YaziVer {
  constructor(opts?: YaziVer.ClientOptions);
  static version: string;
  static downloadUrl: string;
  /** Checks whether YaziVer is running on this computer and accepts this site. Never throws. */
  static check(opts?: YaziVer.ClientOptions): Promise<YaziVer.Availability>;
  /** A link that opens YaziVer with the "add site" form filled in. The user still has to confirm. */
  static addSiteLink(publicKey: string, opts?: { site?: string; port?: number }): string;
  readonly connected: boolean;
  connect(): Promise<YaziVer.ConnectionInfo>;
  disconnect(): void;
  on(event: string, fn: (data: any) => void): this;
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
  }

  export interface JobOptions {
    copies?: number;
    jobName?: string;
  }

  export interface ClientOptions {
    url?: string | string[];
    signer?: (message: string) => Promise<string>;
    timeout?: number;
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
