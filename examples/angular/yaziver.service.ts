/**
 * YaziVer - Angular service.
 * 1. Put yaziver.js (from assets/) in public/
 * 2. Add it to angular.json → build.options:  "scripts": ["public/yaziver.js"]
 * For a signed site, pass { signer } to the constructor call below.
 */
import { Injectable } from '@angular/core';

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

interface JobOptions {
  copies?: number;
  jobName?: string;
}

interface YaziVerClient {
  listPrinters(): Promise<Printer[]>;
  printRaw(printer: string, data: string | Uint8Array, opts?: JobOptions & { charset?: string }): Promise<JobResult>;
  printPdf(printer: string, pdf: Blob | string, opts?: JobOptions & { options?: object }): Promise<JobResult>;
  printPdfUrl(printer: string, url: string): Promise<JobResult>;
  disconnect(): void;
}

declare const YaziVer: new (opts?: {
  signer?: (message: string) => Promise<string>;
  url?: string | string[];
  timeout?: number;
}) => YaziVerClient;

@Injectable({ providedIn: 'root' })
export class YaziVerService {
  readonly client: YaziVerClient = new YaziVer();
}
