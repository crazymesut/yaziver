<!--
  YaziVer - Vue 3 example.
  Put yaziver.js (from assets/) next to this file, then use <YaziVerPrint />.
  For a signed site, pass a signer: <YaziVerPrint :signer="mySigner" />
-->
<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue';
import './yaziver.js'; // registers window.YaziVer

const props = defineProps({ signer: Function });
const pb = new window.YaziVer({ signer: props.signer });

const printers = ref([]);
const printer = ref('');
const status = ref('Connecting...');

async function run(task, done) {
  try {
    await task();
    status.value = done;
  } catch (e) {
    status.value = `${e.code || 'error'}: ${e.message}`;
  }
}

onMounted(() =>
  run(async () => {
    printers.value = await pb.listPrinters();
    printer.value = (printers.value.find((p) => p.isDefault) ?? printers.value[0])?.name ?? '';
  }, 'Ready'),
);
onBeforeUnmount(() => pb.disconnect());

const printLabel = () =>
  run(() => pb.printRaw(printer.value, '^XA^FO50,50^A0N,40,40^FDYaziVer^FS^XZ'), 'Label sent');

function printPdf(event) {
  const file = event.target.files[0];
  if (file) run(() => pb.printPdf(printer.value, file), 'PDF sent');
  event.target.value = '';
}
</script>

<template>
  <div>
    <select v-model="printer">
      <option v-for="p in printers" :key="p.name" :value="p.name">{{ p.name }}</option>
    </select>
    <button :disabled="!printer" @click="printLabel">Print label (ZPL)</button>
    <label>PDF: <input type="file" accept="application/pdf" :disabled="!printer" @change="printPdf" /></label>
    <p>{{ status }}</p>
  </div>
</template>
