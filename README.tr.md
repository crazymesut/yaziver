<p align="center">
  <img src="assets/icons/icon.png" alt="YaziVer" width="128">
</p>

<h1 align="center">YaziVer</h1>

<p align="center"><a href="README.md">English</a> | <b>Türkçe</b></p>

YaziVer, web sitenizin kullanıcının bilgisayarındaki yazıcılara sessizce (yazdırma penceresi açmadan) çıktı göndermesini sağlar. O bilgisayarda çalışan, Rust ile yazılmış küçük bir uygulamadır. Web sayfanız onunla yerel bir WebSocket üzerinden konuşur.

<p align="center">
  <a href="https://youtu.be/GD10AhyJB8c"><img src="docs/images/video-tr.jpg" alt="Video: YaziVer ile web sitenizden kargo etiketi yazdırma" width="640"></a>
</p>

<p align="center"><a href="https://youtu.be/GD10AhyJB8c">Bir dakikalık tanıtım videosunu izleyin</a> | <a href="https://youtu.be/R18PGWYk84I">English</a></p>

```
Web sayfanız  ──WebSocket──▶  YaziVer (kullanıcının bilgisayarı)  ──▶  USB / sistem / ağ yazıcısı
      │
      └──imza isteği──▶  Sunucunuz (private key burada)
```

- Etiket ve fiş yazıcıları için ham komutlar: ZPL, EPL, ESC/POS, PCL
- PDF yazdırma: macOS/Linux'ta CUPS, Windows'ta SumatraPDF (pakette gelir)
- Ham TCP (9100 portu) üzerinden ağ yazıcıları
- Site bazında izin, Ed25519 imzalı istekler, isteğe bağlı siteye özel yazıcı
- Yazıcı takma adları: site `etiket`e basar, hangi yazıcı olduğuna her bilgisayar kendi karar verir
- Yazdırma geçmişi: ne basıldı, hangi siteden, basılamadıysa neden
- 5 dilde yönetim sayfası: Türkçe, English, Deutsch, Français, Español
- Bağımlılıksız JavaScript istemcisi ve Laravel örneği

## İçindekiler

- [Platform desteği](#platform-desteği)
- [Kurulum](#kurulum)
- [Hızlı deneme](#hızlı-deneme)
- [Siteleri yönetme](#siteleri-yönetme)
- [Web sitenizi bağlama (Laravel)](#web-sitenizi-bağlama-laravel)
- [JavaScript API](#javascript-api)
- [WebSocket protokolü](#websocket-protokolü)
- [Hata kodları](#hata-kodları)
- [Komut satırı](#komut-satırı)
- [Ayarlar](#ayarlar)
- [HTTPS / wss ve sertifikalar](#https--wss-ve-sertifikalar)
- [Güvenlik](#güvenlik)
- [Sorun giderme](#sorun-giderme)
- [Kaldırma](#kaldırma)
- [Geliştirme](#geliştirme)

## Platform desteği

| Platform | Arayüz | Sistem yazıcıları | Durum |
|---|---|---|---|
| macOS | Menü çubuğu uygulaması | CUPS (`lp`, `lpstat`) | Destekleniyor |
| Windows | Sistem tepsisi uygulaması | Windows spooler; PDF için SumatraPDF (pakette gelir) | Destekleniyor |
| Linux | Tepsi simgesi yok; `yaziver ui` | CUPS (`lp`, `lpstat`) | Komut satırı + yönetim sayfası |

## Kurulum

### İndirme

| Platform | Dosya |
|---|---|
| macOS (Apple Silicon ve Intel) | [YaziVer-macos.zip](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-macos.zip) |
| Windows x64 | [YaziVer-setup.exe](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-setup.exe) (kurulum dosyası) |
| Windows x64, kurmadan | [YaziVer-windows-x64.zip](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-windows-x64.zip) |
| Linux x64 | [YaziVer-linux-x64.tar.gz](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-linux-x64.tar.gz) |

Tüm sürümler ve checksum'lar [releases sayfasında](https://github.com/crazymesut/yaziver/releases).

### macOS

Homebrew ile:

```bash
brew tap crazymesut/yaziver https://github.com/crazymesut/yaziver
brew trust --cask crazymesut/yaziver/yaziver   # Homebrew 7+
brew install --cask yaziver
```

Ya da elle:

1. `YaziVer.app` dosyasını `/Applications` içine taşıyın. (`.app` yoksa: [macOS uygulamasını paketleme](#macos-uygulamasını-paketleme).)
2. Terminal'de bir kez şunu çalıştırın:

   ```bash
   xattr -dr com.apple.quarantine /Applications/YaziVer.app
   ```

3. `YaziVer.app` uygulamasını açın. İlk açılışta YaziVer:
   - ayar dosyasını ve yerel bir sertifika oluşturur,
   - bu sertifikaya güvenmek için izninizi ister,
   - **Start at login** (bilgisayar açılınca başlat) seçeneğini açar (menüden kapatabilirsiniz).
4. Menü çubuğunda bir yazıcı simgesi belirir. Menü, sisteminizin dilinde açılır.

Uygulamayı ilk açılıştan *önce* kalıcı yerine taşıyın: açılışta başlatma, çalıştırılabilir dosyanın yolunu kaydeder. Sonradan taşırsanız **Start at login** seçeneğini kapatıp açın.

### Windows

1. `YaziVer-setup.exe` dosyasını indirip açın. Windows mavi bir pencere gösterirse **Ek bilgi → Yine de çalıştır** deyin.
2. **Kur**, ardından **Bitti** düğmesine tıklayın. İlk açılışta Windows, YaziVer'in yerel sertifikasına güvenilip güvenilmeyeceğini sorar: **Evet** deyin.
3. Sistem tepsisinde bir yazıcı simgesi belirir. YaziVer, oturum açtığınızda kendiliğinden başlar (menüden kapatabilirsiniz).

Başka bir şey indirmeniz gerekmez: PDF'leri basan [SumatraPDF](https://www.sumatrapdfreader.org/) pakette gelir. Başka bir kopyasını kullanmak için ayarlarda `[pdf] sumatra_path` verin.

YaziVer yalnızca sizin kullanıcınız için, `%LOCALAPPDATA%\Programs\YaziVer` klasörüne, yönetici hakkı istemeden kurulur. [Komut satırı](#komut-satırı) için bu klasördeki `yaziver-cli.exe` dosyasını kullanın.

**Kurmadan kullanmak için:** zip'i kalıcı bir klasöre açın ve `yaziver.exe` dosyasına çift tıklayın.

**Zip'ten kurulum dosyasına geçmek için:** kurulum dosyasını çalıştırın. Çalışan YaziVer'i kapatır, bu yüzden o sırada baskı yapmayın. Siteleriniz ve sertifikalarınız korunur, otomatik başlatma kurulan kopyaya geçer. Ardından eski klasörü silebilirsiniz. `config.toml` dosyanız `yaziver.exe` dosyasının yanındaysa, önce onu `certs` klasörüyle birlikte `%APPDATA%\yaziver\` içine kopyalayın.

### Linux

CUPS kurulu olmalıdır. Chrome ve Firefox'ta sertifikaya otomatik güvenilmesi için `certutil` de kurun (Debian/Ubuntu: `sudo apt install libnss3-tools`).

```bash
yaziver setup   # bir kez: ayar dosyası, sertifikalar, sertifika güveni
yaziver ui      # servisi başlatır ve yönetim sayfasının adresini yazar
```

## Hızlı deneme

YaziVer çalışırken **http://localhost:8182/demo** adresini açın. Demo sayfası bağlanır, yazıcılarınızı listeler ve deneme çıktısı göndermenizi sağlar. Varsayılan ayarlar `localhost` üzerinden açılan sayfalara izin verdiği için ek ayar gerekmez.

## Siteleri yönetme

Menü çubuğundaki veya tepsideki yazıcı simgesine tıklayıp **My sites...** seçin ya da YaziVer çalışırken onu yeniden açın. Tarayıcınızda bir sayfa açılır. Dili üstten seçebilirsiniz. (Linux'ta `yaziver ui` komutunun yazdığı adresi açın.)

### 1. Site oluşturun (ilk bilgisayarda, site başına bir kez)

**Oluştur**'a tıklayın, adresi yazın (`mesutkurt.net`) ve yazıcıyı seçin. İki key alırsınız:

- **Private key**: web sitenizin sunucusuna girer. Yalnızca bir kez gösterilir.
- **Public key**: diğer bilgisayarlarınız içindir.

### 2. Siteyi diğer bilgisayarlara ekleyin

**Ekle**'ye tıklayın, aynı adresi yazın, public key'i yapıştırın ve yazıcıyı seçin. Private key de kabul edilir; yalnızca ondan hesaplanan public key saklanır.

### 3. Sitenin nereye basabileceğini seçin

- **Belirli bir yazıcı**: site yalnızca o yazıcıyı görür ve yalnızca ona basabilir.
- **Tüm yazıcılar**: site bu bilgisayardaki yazıcıları listeleyip birini seçebilir. "Hepsinden birden bas" demek değildir.

### 4. Düzenleme, silme, test

Siteler için **Düzenle** ve **Sil**, deneme çıktısı için **Test** kullanın. Değişiklikler hemen geçerli olur, yeniden başlatmak gerekmez. Kuralları değişen sitenin açık bağlantıları kapatılır.

### 5. Yazıcı takma adları

Aynı yazıcının iki bilgisayarda aynı adı taşıması nadirdir. **Yazıcılar** sekmesinde **Takma ad ekle**'ye tıklayın, `etiket` gibi bir ad yazın ve bu bilgisayarda hangi yazıcı olduğunu seçin. Siteniz her yerde `etiket`e basar:

```js
await pb.printRaw('etiket', zpl);
```

Site takma adı görür, arkasındaki yazıcıyı görmez. Bir yazıcıya kilitli site, yalnızca o yazıcının takma adlarını kullanabilir.

### 6. Ağ yazıcıları

**Yazıcılar** sekmesinde **Yazıcı ekle**'ye tıklayın, ad ve IP adresini yazın (port yazılmazsa 9100). **Bağlantıyı dene**, hiçbir şey basmadan adresi kontrol eder. Yeniden başlatmak gerekmez.

### 7. Yazdırma geçmişi

**Geçmiş** sekmesi son işleri listeler: saat, site, yazıcı ve basılamadıysa hatası. Ayar dosyasının yanındaki `history.jsonl` dosyasında tutulur, basılan içeriği barındırmaz.

### 8. Güncellemeler

Kurulu sürüm, her sekmede başlığın yanında görünür. **Güncelleme** sekmesi bunu en son yayımlanan sürümle ve son kontrol zamanıyla birlikte gösterir.

- **Güncellemeleri otomatik kontrol et** (varsayılan olarak açık, `check_updates` ayarı): YaziVer günde bir kez GitHub'a en son sürümün hangisi olduğunu sorar. Yalnızca sürüm numarası alınır; hiçbir şey indirilmez veya kurulmaz. Ardından tepsi menüsünde **New version available** görünür.
- **Şimdi kontrol et** hemen sorar.
- Tepsi menüsünde (macOS, Windows) başlığında kurulu sürümün yazdığı bir **Güncellemeler (vX.Y.Z)** alt menüsü vardır: **Şimdi kontrol et** ve **Otomatik kontrol et** (aynı ayar). Yeni sürüm bulunursa **Şimdi kontrol et**, **Güncelleme** sekmesini açar ve alt menü yeni sürümü gösterir.
- Daha yeni bir sürüm varsa **vX.Y.Z sürümüne güncelle** düğmesi görünür. YaziVer, GitHub sürümünden paketi ve `SHA256SUMS.txt` dosyasını indirir, `SHA256SUMS.txt` dosyasının YaziVer sürüm anahtarıyla imzalı olduğunu doğrular (Ed25519, açık anahtar uygulamanın içindedir), paketin SHA-256 değerini doğrular, paketi açar, yeni programın çalıştığını ve beklenen sürümü bildirdiğini kontrol eder, sonra kendini değiştirir. Çalışan yazdırma işleri önce tamamlanır (en fazla 15 sn), ardından YaziVer yeniden başlar ve **Güncelleme** sekmesini tekrar açar. Herhangi bir adım başarısız olursa hiçbir şey değişmez. Önceki sürüm bir sonraki başlatmaya kadar yenisinin yanında kalır, sonra silinir.

Neyin değiştirildiği: macOS'ta uygulama paketi (`YaziVer.app`), Windows'ta YaziVer klasöründeki program dosyaları (`config.toml` ve sizin eklediğiniz diğer dosyalar kalır), Linux x64'te `yaziver` dosyası. Siteler, sertifikalar ve geçmiş ayar klasöründe durur ve bunlara dokunulmaz.

Şu durumlarda **Güncelle** düğmesi sunulmaz, yerine sürüm sayfasının bağlantısı gösterilir:

- YaziVer Homebrew ile kurulduysa: `brew upgrade --cask yaziver` çalıştırın.
- Program kurulu bir sürüm değilse (örneğin `cargo build` ile derlenmiş bir dosya) ya da sistem için paket yoksa (ARM üzerinde Linux).
- Ayar dosyası uygulama paketinin içindeyse.
- YaziVer kendi klasörüne yazamıyorsa (örneğin yönetici izni olmadan `/usr/local/bin`): elle güncelleyin.

Linux'ta yeni sürüm aynı terminalde çalışmaya devam eder ve yeni bir yönetim sayfası adresi yazar. YaziVer'i systemd ya da başka bir süreç yöneticisi altında çalıştırıyorsanız, bunun yerine dosyayı değiştirip servisi yeniden başlatarak güncelleyin: süreç yöneticisi yeniden başlayan süreci durdurur.

İmza anahtarı GitHub'da, yalnızca sürüm derlemesinin ve ancak bakımcı sürümü onayladıktan sonra kullanabildiği bir secret olarak durur. Bu yüzden sürüm sayfasında başka yollarla değiştirilmiş ya da yüklenmiş dosyalar reddedilir. Bakımcı hesabının ya da derlemenin ele geçirilmesine karşı korumaz (bkz. [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)). 0.4.0 ve öncesi imzayı henüz kontrol etmez. Bir sürümü (derleme kaynağı kanıtıyla birlikte) kendiniz doğrulamak için [CI](#ci) bölümüne bakın.

## Web sitenizi bağlama (Laravel)

1. `assets/yaziver.js` dosyasını `public/js/` altına kopyalayın.
2. `examples/laravel/YaziVerController.php` dosyasını `app/Http/Controllers/` altına kopyalayın.
3. Private key'i `.env` dosyasına ekleyin:
   ```
   YAZIVER_SECRET_KEY=private-keyiniz
   ```
4. `config/services.php` dosyasına ekleyin:
   ```php
   'yaziver' => ['secret_key' => env('YAZIVER_SECRET_KEY')],
   ```
5. Kimin yazdırabileceğini belirleyin, örneğin `AppServiceProvider::boot()` içinde:
   ```php
   Gate::define('yaziver-print', fn ($user) => $user->can_print);
   ```
6. `routes/web.php` dosyasına ekleyin:
   ```php
   use App\Http\Controllers\YaziVerController;

   Route::post('/yaziver/sign', [YaziVerController::class, 'sign'])
       ->middleware(['auth', 'throttle:240,1']);
   ```
7. Sayfanıza ekleyin:
   ```html
   <select id="yazici"></select>
   <button id="yazdir">Yazdır</button>

   <script src="/js/yaziver.js"></script>
   <script>
   const pb = new YaziVer({
     signer: async (message, request) => {
       const r = await fetch('/yaziver/sign', {
         method: 'POST',
         headers: {
           'Content-Type': 'application/json',
           'Accept': 'application/json',
           'X-CSRF-TOKEN': document.querySelector('meta[name=csrf-token]').content,
         },
         body: JSON.stringify(request),
       });
       if (!r.ok) throw new Error('İmza alınamadı');
       return (await r.json()).signature;
     },
   });

   const liste = document.getElementById('yazici');
   pb.listPrinters().then(yazicilar => {
     for (const p of yazicilar) liste.add(new Option(p.name, p.name, p.isDefault, p.isDefault));
   });

   document.getElementById('yazdir').onclick = () =>
     pb.printPdfUrl(liste.value, '/fatura/42/pdf').catch(e => alert(e.message));
   </script>
   ```

Yalnızca PHP'nin yerleşik `sodium` eklentisi gerekir.

Tarayıcı isteğin tamamını (`call`, `id`, `timestamp` ve gönderilecek `params` JSON'unun kendisi) sunucunuza gönderir. Controller kullanıcıyı (`Gate`), çağrıyı, yazıcıyı (`PRINTERS`) ve zamanı kontrol eder; imzalanacak mesajı kendisi oluşturup imzalar. İmza alabilen herkes siteniz adına yazdırabilir; bu yüzden adresi `auth`, `throttle` ve kendi kontrollerinizin arkasında tutun.

> [!NOTE]
> Bu örneğin eski sürümleri, tarayıcının gönderdiği `message` ne ise onu imzalıyordu. O mesajda params'ın yalnızca SHA-256 özeti bulunduğundan sunucu neyi imzaladığını göremiyordu. Hâlâ böyle bir adres kullanıyorsanız imza yalnızca giriş yapmış bir kullanıcının istediğini kanıtlar; neyin, nereye basıldığını değil. Büyük PDF'ler artık sunucunuzdan bir kez daha geçer; gerekirse `post_max_size` değerini artırın.

Laravel kullanmıyor musunuz? Ed25519 imzası üretebilen her backend olur. Bkz. [İmzalama](#imzalama).

## JavaScript API

### İstemciyi ekleme

[assets/yaziver.js](assets/yaziver.js) dosyasını projenize kopyalayın ya da npm'den kurun (TypeScript tipleri dahil):

```bash
npm i yaziver
```

```js
import YaziVer from 'yaziver';
```

### YaziVer kurulu mu?

```js
const durum = await YaziVer.check();

if (!durum.available) {
  if (durum.reason === 'origin_rejected') {
    mesajGoster('Bu siteyi YaziVer\'e ekleyin: Sitelerim → Ekle');
  } else {
    mesajGoster(`YaziVer'i başlatın ya da indirin: ${durum.downloadUrl}`);
  }
}
```

`check()` hata fırlatmaz. `reason` değeri `not_running` (kurulu değil ya da başlatılmamış; tarayıcı ikisini ayırt edemez) veya `origin_rejected` olur.

### Kullanıcının sitenizi eklemesi

Site kullanıcının bilgisayarında henüz ekli değilse ona bir link verin:

```js
const durum = await YaziVer.check();

if (durum.reason === 'origin_rejected') {
  link.href = YaziVer.addSiteLink('sitenizin-public-keyi');
  link.target = '_blank';
  link.textContent = 'Bu sitenin yazdırmasına izin ver';
}
```

Link, YaziVer'i ekleme formu dolu olarak açar: adresiniz ve public key. Kullanıcı yazıcıyı seçip **Ekle**'ye basar. O tık olmadan hiçbir şey eklenmez; link private key taşıyamaz ve zaten ekli bir siteyi değiştiremez.

Aynı linki yönetim sayfasında, sitenin yanındaki **Paylaş** butonundan da alabilirsiniz.

### İstemci oluşturma

```js
const pb = new YaziVer({
  signer,            // (message, request) => base64 imza (veya onun Promise'i). İmzalı sitelerde zorunlu
  url,               // string veya string[]; sırayla denenir. İsteğe bağlı
  timeout: 60000,    // istek başına zaman aşımı, ms. İsteğe bağlı
});
```

Varsayılan adresler, sırasıyla: `wss://localhost:8181/ws`, `ws://localhost:8182/ws`, `ws://127.0.0.1:8182/ws`.

### Metotlar

| Metot | Döndürdüğü |
|---|---|
| `connect()` | `{ name, version, origin, signatureRequired, url }`. Şart değil: her çağrı gerekirse kendisi bağlanır |
| `disconnect()` | Bağlantıyı kapatır |
| `connected` | Soket açıkken `true` (özellik) |
| `info` | Bağlanırken servisin verdiği bilgi (`connect()` sonucu) ya da `null` (özellik) |
| `on(event, fn)` / `off(event, fn)` | Olaya abone olur / aboneliği kaldırır (`hello`, `close`). Zincirlenebilir |
| `getInfo()` | `{ name, version, os, arch }` |
| `listPrinters()` | `[{ name, kind, isDefault, address? }]`; `kind` değeri `system`, `network` veya `alias` |
| `getDefaultPrinter()` | Yazıcı adı veya `null`. Site bir yazıcıya kilitliyse o yazıcı |
| `printRaw(printer, data, opts?)` | `{ printer, bytes, copies, jobId?, status }` |
| `printPdf(printer, pdf, opts?)` | `{ printer, bytes, copies, jobId?, status }` |
| `printPdfUrl(printer, url, opts?)` | PDF'i aynı sitenin çerezleriyle indirir, sonra basar |
| `call(name, params)` | Düşük seviye protokol çağrısı |
| `YaziVer.addSiteLink(publicKey, opts?)` | Statik. Dolu "site ekle" formunu açan link. `opts`: `{ site, port }` |
| `YaziVer.check(opts?)` | Statik. `{ available: true, version }` ya da `{ available: false, reason, downloadUrl }` |
| `YaziVer.Error` | Statik. Tüm hataların sınıfı: `e.code`, `e.message`, `e.outcomeUnknown` |

`status` işin ne kadar ilerlediğini söyler: `queued` (sistemin yazdırma kuyruğu kabul etti) veya `sent` (tüm baytlar ağ yazıcısına ulaştı). İkisi de kâğıdın çıktığı anlamına gelmez: yazıcının etiketi bitmiş, kâğıt sıkışmış veya yazıcı kapalı olabilir. YaziVer bunu göremez.

`signer` ikinci argüman olarak `request` = `{ call, id, timestamp, params }` alır. `params`, gönderilecek JSON'un kendisidir; böylece sunucunuz imzalamadan önce kontrol edebilir (bkz. Laravel örneği).

### Seçenekler

| Seçenek | Geçerli olduğu | Açıklama |
|---|---|---|
| `copies` | ham, PDF | 1 ile 999 arası. Varsayılan 1 |
| `jobName` | ham, PDF | Yazdırma kuyruğundaki ad, en fazla 120 karakter. Ağ yazıcılarında ve Windows'ta PDF için kullanılmaz |
| `charset` | ham (yalnızca metin) | Metni göndermeden önce kodlar, ör. `windows-1254`. Varsayılan UTF-8 |
| `options` | PDF | Platforma özel yazdırma seçenekleri, aşağıya bakın |

`printRaw` için `data`: string, `Uint8Array`, `ArrayBuffer` veya bayt dizisi. `printPdf` için `pdf`: base64 string, `Blob`, `Uint8Array` veya `ArrayBuffer`.

### Örnekler

```js
// Etiket (ZPL)
await pb.printRaw('Zebra', '^XA^FO50,50^A0N,40,40^FDMerhaba^FS^XZ', { copies: 3, jobName: 'Sipariş 42' });

// Türkçe karakterli fiş
await pb.printRaw('Fis', 'Şeker 10,00 TL\n', { charset: 'windows-1254' });

// İkili ESC/POS
await pb.printRaw('Fis', new Uint8Array([0x1b, 0x40, 0x0a]));

// PDF, macOS/Linux (CUPS seçenekleri)
await pb.printPdf('HP', blob, { options: { media: 'A4', 'fit-to-page': true } });

// PDF, Windows (SumatraPDF ayarları)
await pb.printPdf('HP', blob, { options: { paper: 'A4', fit: true } });

// Hata yakalama
try {
  await pb.printPdfUrl('HP', '/fatura/42/pdf');
} catch (e) {
  if (e.outcomeUnknown) {
    // Zaman aşımı veya kopan bağlantı: iş basılmış olabilir. Körü körüne tekrar denemeyin.
    kullaniciyaSor('Fatura basıldı mı?');
  } else {
    console.error(e.code, e.message);
  }
}

pb.on('close', ({ code, reason }) => console.warn('Bağlantı koptu', code, reason));
```

PDF seçenekleri CUPS'a `-o key=value`, SumatraPDF'e `-print-settings` olarak geçer (`true` yalnızca anahtar olur, `false` hiç gönderilmez). Değerlerde boşluk veya virgül olamaz.

**Ağ** yazıcısına gönderilen PDF olduğu gibi iletilir; yazıcının PDF anlaması gerekir ve `options` uygulanmaz.

### Framework örnekleri

Kopyalayıp kullanabileceğiniz dosyalar. Kurulum adımları her dosyanın başında yazar; hepsi [assets/yaziver.js](assets/yaziver.js) dosyasını kullanır. Angular component’i [servisiyle](examples/angular/yaziver.service.ts) birlikte gelir.

| Framework | Dosya |
|---|---|
| HTML | [examples/html/index.html](examples/html/index.html) |
| JavaScript (ES module) | [examples/javascript/print.js](examples/javascript/print.js) |
| Vue 3 | [examples/vue/YaziVerPrint.vue](examples/vue/YaziVerPrint.vue) |
| React | [examples/react/YaziVerPrint.jsx](examples/react/YaziVerPrint.jsx) |
| Angular 17+ | [examples/angular/yaziver-print.component.ts](examples/angular/yaziver-print.component.ts) |
| Laravel | [examples/laravel/print-example.blade.php](examples/laravel/print-example.blade.php) |

## WebSocket protokolü

Buna yalnızca `yaziver.js` kullanmıyorsanız ihtiyacınız var. `ws://127.0.0.1:8182/ws` adresine bağlanın. Mesajlar JSON metin çerçeveleridir.

Bağlanınca sunucu şunu gönderir:

```json
{ "event": "hello", "data": { "name": "YaziVer", "version": "0.1.0", "origin": "https://mesutkurt.net", "signatureRequired": true } }
```

Origin izinli değilse soket `4003` koduyla kapatılır.

İstek ve yanıtlar:

```json
{ "id": "1", "call": "printers.list", "params": {}, "timestamp": 1797439314000, "signature": "base64..." }
{ "id": "1", "ok": true, "result": [] }
{ "id": "1", "ok": false, "error": { "code": "printer_not_found", "message": "Printer not found: Zebra" } }
```

`id` 1-64 karakterdir. `timestamp` ve `signature` yalnızca `signatureRequired` değeri `true` iken gerekir.

| Çağrı | Parametreler |
|---|---|
| `agent.info` | `{}` |
| `printers.list` | `{}` |
| `printers.default` | `{}` |
| `print.raw` | `{ printer, data, encoding?, charset?, copies?, jobName? }`; `encoding`: `plain` (varsayılan), `base64` veya `hex` |
| `print.pdf` | `{ printer, data, copies?, jobName?, options? }`; `data` base64 |

### İmzalama

Aşağıdaki dört satırı `\n` ile birleştirip Ed25519 ile imzalayın ve 64 baytlık imzayı base64 olarak gönderin:

```
<call>
<id>
<milisaniye cinsinden timestamp>
<params JSON'ının, gönderildiği haliyle bayt bayt, küçük harfli hex SHA-256'sı>
```

YaziVer'in ürettiği private key libsodium formatındadır (64 bayt, base64) ve doğrudan `sodium_crypto_sign_detached()` fonksiyonuna verilebilir. Her imza bir kez kullanılabilir.

## Hata kodları

| Kod | Anlamı |
|---|---|
| `connect_failed` | YaziVer'e ulaşılamadı |
| `connect_timeout` | YaziVer 5 saniye içinde yanıt vermedi |
| `disconnected` | İstek beklerken (veya gönderilemeden) bağlantı kapandı |
| `timeout` | İstemcinin `timeout` süresinde yanıt gelmedi |
| `signer_failed` | `signer` imza döndürmedi |
| `origin_rejected` | Site bu bilgisayarda izinli değil |
| `signer_missing` | Site imza istiyor ama `signer` verilmemiş |
| `insecure_context` | İmzalama için sayfa HTTPS üzerinden ya da localhost'tan açılmalı |
| `signature_required` | İstekte `timestamp` veya `signature` yok |
| `signature_invalid` | İmza, sitenin public key'i ile doğrulanmadı |
| `signature_expired` | Zaman damgası izin verilen saat farkının dışında |
| `replay` | İmza daha önce kullanılmış |
| `busy` | Kısa sürede çok fazla imzalı istek geldi (saat farkı penceresinde 100.000'den fazla); biraz sonra tekrar deneyin |
| `printer_not_found` | Bu adda yazıcı yok |
| `printer_not_allowed` | Site başka bir yazıcıya kilitli |
| `direct_network_disabled` | `allow_direct_network` kapalıyken `tcp://` adresi kullanıldı |
| `network_error` | Ağ yazıcısına bağlanılamadı veya yazılamadı |
| `print_failed` | CUPS, Windows spooler veya SumatraPDF hata verdi ya da kurulu değil |
| `print_timeout` | CUPS veya SumatraPDF zamanında bitmedi (sorgular için 30 sn, iş göndermek için 2 dk, SumatraPDF için 5 dk) ve durduruldu. İş kuyrukta kalmış olabilir |
| `fetch_failed` | `printPdfUrl` PDF'i indiremedi |
| `bad_data` | Veri boş veya çözülemiyor, charset bilinmiyor ya da dosya PDF değil |
| `bad_params` | Geçersiz parametre, `copies` veya PDF seçeneği |
| `bad_request` | Bozuk mesaj |
| `unknown_call` | Bilinmeyen `call` |
| `internal` | YaziVer içinde beklenmeyen hata |

Bir `print.*` çağrısında `timeout` ve `disconnected` için `e.outcomeUnknown` değeri `true` olur: kaybolan iş değil, yanıttır. Tekrar denemek iki kez basmaya (ikinci etiket, ikinci fiş) yol açabilir. `network_error` mesajı, hiçbir şeyin gönderilmediğini (bağlanılamadı) ya da hatadan önce kaç kopyanın tamamen gönderildiğini söyler.

## Komut satırı

macOS'ta çalıştırılabilir dosya uygulamanın içindedir: `/Applications/YaziVer.app/Contents/MacOS/yaziver`.

| Komut | Açıklama |
|---|---|
| `yaziver` | macOS/Windows'ta tepsi uygulaması, Linux'ta servis |
| `yaziver app` | Tepsi uygulaması (macOS/Windows) |
| `yaziver run` | Yalnızca servis, arayüz yok |
| `yaziver ui` | Servis + yönetim sayfasının adresi |
| `yaziver setup [--skip-trust]` | Ayar dosyasını ve sertifikaları oluşturur, sertifikaya güvenir |
| `yaziver add-site <origin...>` | Site ekler ve yeni key çifti üretir |
| `yaziver add-site <origin...> --public-key <K>` | Var olan public key ile site ekler |
| `yaziver add-site <origin...> --unsigned` | İmzasız site ekler (yalnızca iç ağ / geliştirme) |
| `yaziver keygen` | Ayarlara dokunmadan key çifti üretir |
| `yaziver printers` | Yazıcıları listeler |
| `yaziver trust-ca` / `untrust-ca` | Yerel sertifikaya güvenir / güveni kaldırır |
| `yaziver status` | Ayar dosyası yolu, adresler, sertifikalar ve siteler |

Genel seçenekler: `-c, --config <dosya>`, `-h, --help`, `-V, --version`. Log seviyesi `RUST_LOG` ile ayarlanır (ör. `RUST_LOG=debug yaziver run`).

Komut satırında origin, protokolüyle yazılır: `yaziver add-site https://mesutkurt.net https://www.mesutkurt.net`.

## Ayarlar

`config.toml` şu sırayla aranır:

1. `--config` ile verilen dosya
2. çalıştırılabilir dosyanın yanındaki `config.toml` (taşınabilir kurulum)
3. işletim sisteminin ayar klasörü:
   - macOS: `~/Library/Application Support/yaziver/`
   - Windows: `%APPDATA%\yaziver\`
   - Linux: `~/.config/yaziver/`

Sertifikalar, ayar dosyasının yanındaki `certs/` klasöründe tutulur. Açıklamalı şablon: [config.example.toml](config.example.toml).

```toml
listen = "127.0.0.1:8182"
max_message_mb = 64
max_clock_skew_secs = 300
allow_direct_network = false
check_updates = true

[tls]
enabled = true
listen = "127.0.0.1:8181"

[pdf]
# sumatra_path = "C:/Program Files/SumatraPDF/SumatraPDF.exe"

[[sites]]
origin = "https://mesutkurt.net"
require_signature = true
public_key = "base64-public-key"
printer = "Zebra"

[[network_printers]]
name = "Depo-Zebra"
address = "192.168.1.50:9100"

[[aliases]]
name = "etiket"
printer = "Depo-Zebra"
```

Yukarıdaki `public_key` örnektir; gerçeğini kullanın (`yaziver keygen`).

| Ayar | Varsayılan | Açıklama |
|---|---|---|
| `listen` | `127.0.0.1:8182` | `ws://` sunucusunun adresi |
| `max_message_mb` | `64` | Tek mesajın en büyük boyutu, 1-1024 MB. Çok büyük PDF'ler için artırın |
| `max_clock_skew_secs` | `300` | İmzalı isteklerde izin verilen saat farkı, 10 ile 86400 saniye arası |
| `allow_direct_network` | `false` | Sitenin gönderdiği herhangi bir `tcp://host:port` adresine basmaya izin verir |
| `check_updates` | `true` | Günde bir kez GitHub'a yeni sürüm var mı diye sorar (tepsi uygulaması ve `yaziver ui`). Yalnızca sürüm numarası alınır; bkz. [Güncellemeler](#8-güncellemeler) |
| `tls.enabled` | `true` | `wss://` sunucusunu çalıştırır |
| `tls.listen` | `127.0.0.1:8181` | `wss://` sunucusunun adresi. `listen` ile aynı olamaz |
| `tls.cert`, `tls.key` | boş | Üretilen yerine kendi sertifikanızı kullanır. İkisi birlikte verilir |
| `pdf.sumatra_path` | otomatik bulunur | SumatraPDF yolu (Windows) |
| `sites[].origin` | zorunlu | `scheme://host[:port]`, yol olmadan |
| `sites[].require_signature` | `false` | İmzalı istek zorunluluğu. `public_key` gerektirir |
| `sites[].public_key` | boş | Ed25519 public key, base64 |
| `sites[].printer` | boş | Siteyi bu yazıcıya kilitler. Boşsa tüm yazıcılar |
| `network_printers[].name` | zorunlu | Sitelerin yazıcıya hitap ettiği ad |
| `network_printers[].address` | zorunlu | `host:port` |
| `aliases[].name` | zorunlu | Sitelerin bastığı ad |
| `aliases[].printer` | zorunlu | Bu bilgisayarda karşılık geldiği sistem ya da ağ yazıcısı |

Dosyada hiç `sites` yoksa iki varsayılan `localhost` kaydı geçerlidir.

`origin` içinde `*`; protokolün, tek bir alt alan adı seviyesinin ya da portun yerine geçer: `*://localhost:*`, `https://*.mesutkurt.net`. `https://*.mesutkurt.net`; `https://mesutkurt.net` ya da `https://a.b.mesutkurt.net` ile eşleşmez. Eşleşen ilk kayıt geçerlidir.

Siteler, ağ yazıcıları ve takma adlar çalışırken algılanır; silinen veya değişen bir sitenin açık bağlantıları kapatılır (`4003` / `1012`) ve istemci yeni kurallarla yeniden bağlanır. Adresler, TLS, `max_message_mb` ve `max_clock_skew_secs` için yeniden başlatın.

Kullanılamayan bir ayar dosyası (bozuk TOML, takma adda bilinmeyen yazıcı, key'siz imzalı site, …) servisi nedenini yazarak durdurur. Geçerli ama riskli ayarlar (loopback olmayan bir adresi dinlemek, `localhost` dışında imzasız bir site, `allow_direct_network`) başlangıçta ve her yeniden yüklemede uyarı olarak loglanır. YaziVer'in yaptığı ayar değişiklikleri atomik yazılır (geçici dosya + yeniden adlandırma); bir çökme yarım dosya bırakmaz.

## HTTPS / wss ve sertifikalar

YaziVer hem `ws://` (8182) hem `wss://` (8181) sunar. Chrome, Edge ve Firefox localhost'ta `ws://` kullanabilir; Safari ve daha katı ortamlar `wss://` ister, bunun için yerel sertifikaya güvenilmesi gerekir.

- Sertifika otoritesi sizin bilgisayarınızda üretilir ve oradan çıkmaz. Yalnızca `localhost`, `127.0.0.1` ve `::1` için geçerlidir.
- `localhost` sertifikası süresi dolmadan kendini yeniler.
- macOS: login anahtar zincirinde güvenilir yapılır.
- Windows: kullanıcı deposuna eklenir, yönetici hakkı gerekmez. Firefox için `about:config` içinde `security.enterprise_roots.enabled` değerini `true` yapın.
- Linux: `certutil` ile Chrome ve Firefox NSS veritabanlarına eklenir.

## Güvenlik

- Yalnızca listedeki siteler bağlanabilir.
- Key'li sitelerde her istek Ed25519 ile imzalanır. İzin verilen aralığın (varsayılan ±5 dakika) dışındaki zaman damgaları ve tekrar kullanılan imzalar reddedilir.
- Servis varsayılan olarak `127.0.0.1` adresini dinler ve DNS rebinding'e karşı `Host` başlığını kontrol eder.
- `allow_direct_network` açılmadıkça siteler yalnızca ayarlarda tanımlı ağ yazıcılarına ulaşabilir.
- Yönetim sayfası rastgele bir yerel portta çalışır ve her açılışta değişen bir token ister.
- Yerel sertifika otoritesi yalnızca `localhost`, `127.0.0.1` ve `::1` ile sınırlıdır.
- Sınırlar: 128 açık bağlantı, bağlantı başına 4 ve toplamda 32 eşzamanlı istek (diğerleri bekler), mesaj başına `max_message_mb`. Sistem yazdırma komutları süre sınırını aşınca durdurulur.
- Kapanırken (tepsi menüsü, Ctrl+C veya SIGTERM) YaziVer yeni iş almaz ve çalışan işler için 15 saniyeye kadar bekler; böylece bir etiket yarıda kesilmez.

Tehdit modeli, her kontrolün neye karşı koruduğu ve neye karşı korumadığı [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md) dosyasındadır. Güvenlik açığı bildirmek için [SECURITY.md](SECURITY.md) dosyasına bakın.

> [!WARNING]
> Varsayılan ayarlar, **`localhost` veya `127.0.0.1` üzerinden, port belirtilerek açılan her sayfanın key olmadan yazdırmasına** izin verir. Üretim bilgisayarlarında `*://localhost:*` ve `*://127.0.0.1:*` sitelerini silin. Silindiklerinde demo sayfası çalışmaz.

## Sorun giderme

| Sorun | Çözüm |
|---|---|
| `connect_failed` | O bilgisayarda YaziVer'in çalıştığını kontrol edin: http://localhost:8182 adını ve sürümünü döndürmeli |
| `origin_rejected` | Siteyi o bilgisayara ekleyin. Protokol, alt alan adı (`www.`) ve port eşleşmeli |
| `printer_not_found` | Adı `yaziver printers` çıktısıyla karşılaştırın; birebir aynı olmalı |
| `printer_not_allowed` | Site başka bir yazıcıya kilitli. Siteyi düzenleyin |
| `signature_invalid` | Sunucudaki private key ile bilgisayardaki public key eşleşmiyor |
| `signature_expired` | Bilgisayarın saatini kontrol edin |
| Tarayıcı yerel ağ izni soruyor | **İzin ver** deyin |
| Chrome'da çalışıyor, Safari'de çalışmıyor | Safari `wss://` ister. `yaziver trust-ca` çalıştırın |
| Windows'ta PDF basmıyor | `SumatraPDF.exe`, `yaziver.exe` dosyasının yanında olmalı; 0.4.0 ve önceki paketlerde yoktur. YaziVer'i güncelleyin ya da `pdf.sumatra_path` verin |
| Bir etiket iki kez basıldı | Sayfa `timeout`/`disconnected` sonrası tekrar denedi. Tekrar denemeden önce `e.outcomeUnknown` değerine bakın, bkz. [Hata kodları](#hata-kodları) |
| Menüde **Not running** yazıyor | Genellikle 8182 portunu başka bir program kullanıyordur. `listen` değerini değiştirin, yeniden başlatın ve yeni adresi istemciye `url` olarak verin |

## Kaldırma

**Windows'ta `YaziVer-setup.exe` ile kurduysanız:** **Ayarlar → Uygulamalar → Yüklü uygulamalar** bölümünden YaziVer'i kaldırın. Sertifika güveni (Windows onayınızı ister) ve otomatik başlatma da kaldırılır. Sitelerinizin, sertifikalarınızın ve yazdırma geçmişinizin silinip silinmeyeceği size sorulur.

**Diğer durumlarda:**

1. Menüden **Start at login** seçeneğini kapatın, sonra **Quit** deyin.
2. Sertifika güvenini kaldırın: `yaziver untrust-ca`
3. Uygulamayı ya da çalıştırılabilir dosyayı silin.
4. [Ayarlar](#ayarlar) bölümündeki ayar klasörünü silin. Siteleriniz ve sertifikalar silinir.

## Geliştirme

[Rust](https://rustup.rs) kurun, sonra:

```bash
cargo test                # birim + entegrasyon testleri (sahte yazıcılar, donanım gerekmez)
cargo build --release     # target/release/yaziver  (Windows'ta .exe)
cargo run -- ui           # yönetim sayfasıyla yerelde çalıştırır
npm test                  # JavaScript istemci testleri (Node 20+)
npm run typecheck         # TypeScript tanımları
```

Tüm kontrollerin listesi [CONTRIBUTING.md](CONTRIBUTING.md), gerçek yazıcıyla yapılması gereken testler [docs/HARDWARE_TESTING.md](docs/HARDWARE_TESTING.md) dosyasındadır.

### macOS uygulamasını paketleme

```bash
cargo build --release
APP=dist/YaziVer.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/yaziver "$APP/Contents/MacOS/"
cp assets/icons/icon.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>YaziVer</string>
  <key>CFBundleIdentifier</key><string>net.mesutkurt.yaziver</string>
  <key>CFBundleExecutable</key><string>yaziver</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSUIElement</key><true/>
</dict></plist>
EOF
codesign --force -s - "$APP"   # ad-hoc imza
```

Çıkan uygulama, derlediğiniz mimari içindir.

### Windows kurulum dosyasını derleme

[installer/yaziver.iss](installer/yaziver.iss) bir [Inno Setup 6](https://jrsoftware.org/isinfo.php) betiğidir. [build.yml](.github/workflows/build.yml) içindeki `windows` işi, paketlenecek klasörü hazırlar, kurulum dosyasını derler, kurmayı ve kaldırmayı test eder. Bir daldan kurulum dosyası almak için bu workflow'u elle çalıştırıp `windows` artifact'ini indirin.

### CI

[.github/workflows/ci.yml](.github/workflows/ci.yml) her push ve pull request'te çalışır: Linux, macOS ve Windows'ta biçim kontrolü, Clippy, birim ve entegrasyon testleri ve release derlemesi; JavaScript testleri, TypeScript tanımları ve npm paket içeriği; ve `cargo audit`.

[.github/workflows/build.yml](.github/workflows/build.yml); Windows x64 (zip ve kurulum dosyası), macOS (universal) ve Linux x64 paketlerini derler. `v*` etiketlerinde veya elle çalışır, paketleri workflow artifact'i olarak yükler. `v*` etiketinde ayrıca `SHA256SUMS.txt` ve imzalı derleme kaynağı kanıtı (build provenance attestation) ile GitHub Release olarak yayınlar. İndirdiğiniz dosyayı kontrol etmek için:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
gh attestation verify YaziVer-macos.zip --repo crazymesut/yaziver
```

### Proje yapısı

| Yol | İçerik |
|---|---|
| `src/` | Uygulama: sunucu, protokol, güvenlik, yazdırma, tepsi, yönetim sayfasının backend'i |
| `assets/yaziver.js` | JavaScript istemcisi |
| `assets/ui.html`, `assets/demo.html` | Yönetim ve demo sayfaları, binary içine gömülür |
| `assets/lang/` | Çeviriler, dil başına bir JSON dosyası. Yeni dil için `en.json` dosyasını `xx.json` olarak kopyalayın, çevirin ve yeniden derleyin |
| `assets/icons/` | Uygulama, tepsi ve Windows ikonları |
| `installer/` | Windows kurulum betiği ve SumatraPDF lisansı |
| `examples/` | HTML, JavaScript, Vue, React, Angular ve Laravel örnekleri |
| `tests/` | Entegrasyon testleri (gerçek servis, sahte yazıcılar) ve `tests/js/` istemci testleri |
| `docs/` | Mimari, güvenlik modeli, donanım test listesi |
| `config.example.toml` | Ayar şablonu, binary içine de gömülür |

## Lisans

[MIT](LICENSE)

Windows paketlerinde ayrıca [SumatraPDF](https://github.com/sumatrapdfreader/sumatrapdf) programının değiştirilmemiş bir kopyası bulunur. Ayrı bir programdır ve lisansı GPLv3'tür. Bkz. [installer/SumatraPDF-LICENSE.txt](installer/SumatraPDF-LICENSE.txt).

## Yapımcı

**Mesut KURT**, [mesutkurt.net](https://mesutkurt.net)
