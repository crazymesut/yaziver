/** YaziVer - Angular (17+) standalone component. Use as <app-yaziver-print />. */
import { Component, OnInit, inject, signal } from '@angular/core';
import { Printer, YaziVerService } from './yaziver.service';

@Component({
  selector: 'app-yaziver-print',
  standalone: true,
  template: `
    <select #select (change)="printer.set(select.value)">
      @for (p of printers(); track p.name) {
        <option [value]="p.name" [selected]="p.name === printer()">{{ p.name }}</option>
      }
    </select>
    <button [disabled]="!printer()" (click)="printLabel()">Print label (ZPL)</button>
    <label>
      PDF:
      <input type="file" accept="application/pdf" [disabled]="!printer()" (change)="printPdf($event)" />
    </label>
    <p>{{ status() }}</p>
  `,
})
export class YaziVerPrintComponent implements OnInit {
  private readonly pb = inject(YaziVerService).client;

  readonly printers = signal<Printer[]>([]);
  readonly printer = signal('');
  readonly status = signal('Connecting...');

  ngOnInit(): void {
    this.run(async () => {
      const list = await this.pb.listPrinters();
      this.printers.set(list);
      this.printer.set((list.find((p) => p.isDefault) ?? list[0])?.name ?? '');
    }, 'Ready');
  }

  printLabel(): void {
    this.run(() => this.pb.printRaw(this.printer(), '^XA^FO50,50^A0N,40,40^FDYaziVer^FS^XZ'), 'Label sent');
  }

  printPdf(event: Event): void {
    const input = event.target as HTMLInputElement;
    const file = input.files?.[0];
    if (file) this.run(() => this.pb.printPdf(this.printer(), file), 'PDF sent');
    input.value = '';
  }

  private async run(task: () => Promise<unknown>, done: string): Promise<void> {
    try {
      await task();
      this.status.set(done);
    } catch (e) {
      const err = e as { code?: string; message: string };
      this.status.set(`${err.code ?? 'error'}: ${err.message}`);
    }
  }
}
