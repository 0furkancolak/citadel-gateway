<p align="center"><img src="assets/logo/logo.svg" width="128" alt="citadel-gateway logosu"></p>

# citadel-gateway

[English](README.en.md)

HTTP servislerinin önünde duran küçük bir ağ geçidi. Gelen isteğin API anahtarını ve yol iznini kontrol eder, anahtar başına hız sınırı uygular ve isteği yoluna göre doğru servise iletir. Bir yolun birden çok hedefi olabilir. İsterseniz HTTPS ile dinler, kota tutar, yanıtları önbelleğe alır ve ölçümlerini canlı ekranda gösterir. İstek ve yanıt gövdeleri belleğe toplanmadan akar.

## Kurulum

**macOS ve Linux**, [Homebrew](https://brew.sh) ile. Mac paketi Apple Silicon ve Intel işlemcide çalışır:

```sh
brew install 0furkancolak/tap/citadel-gateway
```

**Windows**, [Scoop](https://scoop.sh) ile:

```powershell
scoop bucket add 0furkancolak https://github.com/0furkancolak/scoop-bucket
scoop install citadel-gateway
```

Kurulum dosyaları [son sürümün sayfasında](https://github.com/0furkancolak/citadel-gateway/releases/latest): Windows için `-setup.exe`, Debian ve Ubuntu için `.deb`. Windows dosyası imzasız olduğu için ilk açılışta uyarı çıkar.

**Paketten:** [Releases](https://github.com/0furkancolak/citadel-gateway/releases) sayfasından sisteminize uygun dosyayı indirebilirsiniz. Mac (Apple Silicon ve Intel) ile x86_64 Windows için `.zip`, x86_64 Linux için `.tar.gz` vardır. Linux paketi glibc 2.35 veya daha yenisini ister (örneğin Ubuntu 22.04). Linux'ta:

```sh
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf citadel-gateway-0.2.0-x86_64-unknown-linux-gnu.tar.gz
cd citadel-gateway-0.2.0-x86_64-unknown-linux-gnu
./citadel-gateway --version
```

Mac'te:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
unzip citadel-gateway-0.2.0-universal-apple-darwin.zip
cd citadel-gateway-0.2.0-universal-apple-darwin
./citadel-gateway --version
```

Mac paketi imzalı ve Apple onaylıdır. Intel tarafı Rosetta ile denendi, gerçek bir Intel Mac'te denenmedi. Windows paketi imzasızdır, elle indirilirse Windows ilk açılışta uyarır.

Programı her klasörden adıyla çağırmak isterseniz `~/.local/bin` klasörüne kopyalayabilirsiniz. Bu klasör macOS'ta `PATH` içinde değildir, `~/.zshrc` dosyasına şu satırı ekleyebilirsiniz: `export PATH="$HOME/.local/bin:$PATH"`

**Kaynaktan:** Rust'ın güncel kararlı sürümü ve bir C derleyicisi yeterlidir (TLS kitaplığı `aws-lc-rs` C kodu içerir). Mac'te derleyici Xcode komut satırı araçlarıyla gelir.

```sh
cargo build --release
```

Program `target/release/citadel-gateway` yolunda oluşur.

## Çalıştırma

Aşağıdaki örneklerde program ve `gateway.example.toml` bulunduğunuz klasördedir. Paketten kurduysanız böyledir, kaynaktan derlediyseniz `./citadel-gateway` yerine `./target/release/citadel-gateway` yazabilirsiniz.

Yeni bir anahtar üretebilirsiniz. Anahtar yalnızca bu çıktıda görünür, dosyaya yazılmaz:

```sh
./citadel-gateway new-key mobil
```

```
API key, shown only this once:

cgw_<64 onaltılık basamak>

Entry for the config:

[[keys]]
name = "mobil"
sha256 = "<anahtarın özeti>"
```

Elinizdeki bir anahtarın özetini de alabilirsiniz. Anahtar standart girdiden okunduğu için kabuk geçmişine ve süreç listesine düşmez:

```sh
./citadel-gateway hash-key < anahtar.txt
```

`new-key` çıktısındaki `[[keys]]` bölümünü yapılandırma dosyasına ekleyebilirsiniz. Bütün ayarlar [gateway.example.toml](gateway.example.toml) dosyasında açıklamalarıyla bulunur. En kısa hali:

```toml
[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobil"
sha256 = "8870895223703bb755483b5051e73d32cd9d64a35691a1c71fc5425341b61239"
# İsteğe bağlı, yalnızca bu anahtar için:
rate_limit = { requests_per_second = 50, burst = 100 }

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

Örnek yapılandırmayı bir dosya sunucusuyla deneyebilirsiniz. Dosyalar ayrı bir dizinden sunulur, böylece çalıştığınız klasör dışarı açılmaz:

```sh
mkdir -p site
echo merhaba > site/a.txt
python3 -m http.server 9002 --bind 127.0.0.1 -d site &
./citadel-gateway gateway.example.toml &
curl -i -H 'X-API-Key: ornek-anahtar-gercekte-kullanmayin' http://127.0.0.1:8080/api/files/a.txt
```

```
HTTP/1.1 200 OK
server: SimpleHTTP/0.6 Python/3.13.18
content-type: text/plain
content-length: 8

merhaba
```

Ağ geçidinin kendi çıktısı:

```
metrics on http://127.0.0.1:9464/metrics
listening on http://127.0.0.1:8080
200 GET /api/files/a.txt client=ornek 4ms
401 GET /api/files/a.txt client=- 0ms
429 GET /api/files/a.txt client=ornek 0ms
```

Diğer komutlar:

- `check <ayar.toml>`: Ayarı programı başlatır gibi denetler ama hiçbir adresi dinlemez ve dosya yazmaz. Hatayı satırıyla söyler, süresi geçmiş anahtar veya TLS'siz dışa açık adres gibi durumlar için uyarır.
- `routes <ayar.toml>`: Hangi yolun nereye gittiğini, öncelik sırasıyla yazar.
- `monitor <adres>`: Çalışan ağ geçidini canlı izler. Adres, ayardaki `metrics_listen` değeridir. `q` ile çıkabilirsiniz.

`routes gateway.example.toml` çıktısı:

```
/api/files  -> http://127.0.0.1:9002, without the prefix
/users      -> http://127.0.0.1:9001 | http://127.0.0.1:9003 (weight 2)
```

`monitor 127.0.0.1:9464` ekranından kısaltılmış bir örnek (anahtarlar için de süre sütunu olmayan benzer bir tablo vardır):

```
citadel-gateway 127.0.0.1:9464   19.0 req/s
┌Routes─────────────────────────────────────────────────────────────────┐
│name                      req/s     total     4xx/s     5xx/s    avg ms│
│/users                     10.0        53       0.0       0.0       4.1│
│/api/files                  9.0        55       0.0       0.0       2.0│
└───────────────────────────────────────────────────────────────────────┘
┌Targets────────────────────────────────────────────────────────────────┐
│route                          target                         state    │
│/users                         127.0.0.1:9001                 in use   │
└───────────────────────────────────────────────────────────────────────┘
```

Ayarı değiştirdikten sonra programı kapatmadan yeniden okutabilirsiniz:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

Yeni ayar geçerliyse `config reloaded` yazılır. Bozuksa hata yazılır ve eski ayar sürer. Açık bağlantılar kopmaz, süren istekler başladıkları ayarla biter ve hız sınırı sayaçları sıfırlanmaz. `listen`, `max_connections`, `metrics_listen` ve TLS'in açık olup olmadığı yalnızca yeniden başlatınca değişir. `watch_config = true` yazılırsa dosya değişince ayar kendiliğinden okunur. Program bir terminalde çalışıyorsa terminal penceresi kapanınca o da kapanır.

Windows'ta `SIGHUP` yoktur. Ayarı kapatmadan yeniden okutmak için `watch_config = true` yazabilirsiniz.

Ctrl-C veya `SIGTERM` gelince yeni bağlantı alınmaz, süren isteklere `shutdown_timeout_ms` kadar süre tanınır ve program kapanır. İkinci bir sinyal bu süreyi beklemeden kapatır. Windows'ta aynı işi Ctrl+C ve Ctrl+Break yapar. Orada pencere kapanınca program yine süren istekleri bekler, ama Windows yaklaşık 5 saniye sonra onu zorla kapatır.

Çıkış kodları: 0 başarılı, 1 çalışma veya yapılandırma hatası, 2 yanlış kullanım. Sürümü `--version` ile görebilirsiniz.

Günlükteki süre, isteğin alınmasından yanıt başlıklarının hazır olmasına kadar geçer. Gövdenin aktarımı bu süreye dahil değildir.

## Nasıl çalışır

Her istek sırayla şu adımlardan geçer:

1. **Adres:** `allowed_ips` ve `denied_ips` varsa önce bunlara bakılır. İstemcinin adresi bağlantıdan alınır, `X-Forwarded-For` yalnızca `trusted_proxies` listesindeki bir vekilden gelirse dikkate alınır.
2. **Anahtar:** `X-API-Key` değerinin SHA-256 özeti, kayıtlı bütün özetlerle sabit zamanda karşılaştırılır. Yapılandırmada yalnızca özet durur.
3. **Hız sınırı:** Her anahtarın kendi jeton kovası vardır. `burst` kadar istek bir anda geçebilir, kova saniyede `requests_per_second` hızıyla dolar. Ardından anahtarın yol iznine, yolun kendi hız sınırına ve anahtarın kotasına bakılır.
4. **Yönlendirme:** İsteğin alan adına (`host`) ait yollar önce gelir, aralarında eşleşen en uzun ön ek kazanır. `/users`, `/users/1` yolunu kapsar ama `/users-old` yolunu kapsamaz. İçinde `..` bulunan yollar (`%2e%2e`, `%252e%252e` ve `..;` gibi biçimleri dahil) reddedilir. Eşleştirmede yüzde kodlamasının farklı yazılışları eşit sayılır: `/ürün` ön eki `/%C3%BCr%C3%BCn` ve `/%c3%bcr%c3%bcn` yollarını da kapsar. Servise istemcinin yazdığı hali gider.
5. **Hedef seçimi:** `upstreams` listesindeki hedefler ağırlıklarına göre sırayla kullanılır. Bağlantı kurulamayan hedef 10 saniye, sağlık denetiminden geçemeyen hedef düzelene kadar sona bırakılır. İstek yalnızca hiç gönderilmemişse başka hedefte denenir, böylece bir işlem iki kez yapılmaz.
6. **İletme:** Yalnızca tek bağlantıyı ilgilendiren başlıklar (`Connection`, `Transfer-Encoding`, `Upgrade` ve benzerleri) iki yönde de ayıklanır. `X-API-Key` silinir, `Host` hedef servise göre yazılır, bağlanan adres `X-Forwarded-For` başlığına eklenir, istemcinin protokolü `X-Forwarded-Proto` ile bildirilir. Her isteğin bir `X-Request-Id` değeri olur: istemcininki uygunsa korunur, değilse yenisi üretilir, servise ve yanıta yazılır. `strip_prefix` açıksa servisin `Location: /dizin/` gibi yönlendirmelerine ön ek geri eklenir.

HTTP ayrıştırmasını `hyper`, TLS'i `rustls` yapar.

Ağ geçidinin kendi yanıtları `{"error":"..."}` biçimindedir:

| Kod | Anlamı |
| --- | --- |
| 400 | Yolda `..` var veya gövde bozuk |
| 401 | Anahtar yok, yanlış, birden fazla veya süresi geçmiş |
| 403 | Anahtarın bu yola veya adresin ağ geçidine izni yok |
| 404 | Yola uyan kural yok |
| 408 | İstemci gövdeyi zamanında göndermedi |
| 413 | Gövde `max_body_bytes` sınırını aşıyor |
| 429 | Hız sınırı, kota veya yanlış anahtar sınırı doldu; `Retry-After` kaç saniye bekleneceğini söyler |
| 431 | İstek satırı ve başlıklar 64 KB'ı veya 100 başlığı aşıyor (gövdesiz yanıt) |
| 502 | Servise ulaşılamadı veya yanıtı bozuk |
| 503 | Yol bakımda veya bütün hedeflerin devresi açık |
| 504 | Servis `upstream_timeout_ms` içinde yanıta başlamadı veya bağlantı isteğine en çok 3 saniye içinde karşılık vermedi |

Yanıt akmaya başladıktan sonra servis `stream_idle_timeout_ms` boyunca susarsa bağlantı kesilir. Durum kodu gönderilmiş olduğu için istemci bunu yarım kalmış yanıt olarak görür.

İstemci bağlantısında `upstream_timeout_ms` ile `stream_idle_timeout_ms` toplamı kadar süre tek bayt bile ilerlemezse bağlantı kapatılır. Böylece yüklemeyi yarıda bırakan veya yanıtı okumayan bir istemci bağlantı yerini süresiz tutamaz.

Yapılandırma hataları satır numarasını ve bilinen alan adını söyler. Yanlış yere yazılmış bir anahtar ekrana düşmesin diye dosyadaki değerler ve tanınmayan adlar yazılmaz.

Kodun düzeni:

| Dosya | Görevi |
| --- | --- |
| `server.rs`, `connections.rs`, `client_stream.rs`, `tls.rs` | Bağlantıları kabul etme, TLS ve düzgün kapatma |
| `proxy.rs`, `forward.rs` | Bir isteğin izlediği yol ve servise iletilmesi |
| `peer.rs`, `addresses.rs`, `keys.rs`, `rate_limit.rs`, `failed_keys.rs`, `quota.rs` | İstemciyle ilgili kurallar |
| `routes.rs`, `hosts.rs`, `limits.rs`, `headers.rs`, `header_rules.rs`, `fixed_reply.rs`, `cors.rs`, `websocket.rs` | Yolla ilgili kurallar |
| `targets.rs`, `health.rs`, `breaker.rs`, `upstream_client.rs` | Hedef seçimi ve servis bağlantıları |
| `cache.rs`, `body.rs` | Yanıt önbelleği, akan gövdelerin sınırları |
| `live.rs`, `signals.rs`, `file_watch.rs` | Ayarı ve sertifikayı yeniden okuma, sinyaller |
| `open_files.rs` | macOS'ta açık dosya sınırını yükseltme |
| `log.rs`, `request_id.rs`, `metrics.rs`, `metrics_server.rs`, `monitor.rs` | Günlük, ölçümler ve izleme ekranı |
| `config.rs`, `inspect.rs`, `new_key.rs`, `reply.rs`, `calendar.rs` | Yapılandırma, komutlar, hata yanıtları, tarih hesabı |

Testleri `cargo test` ile çalıştırabilirsiniz. Uçtan uca testler derlenen programı başlatır ve yerel sahte servislerle konuşur, dış internete çıkmaz.

### İsteğe bağlı özellikler

Hepsi [gateway.example.toml](gateway.example.toml) dosyasında örnekleriyle bulunur. Yazılmadıklarında kapalıdırlar, yalnızca `/healthz` varsayılan olarak açıktır. Eski ayar dosyaları değişmeden çalışır.

- **Yol izni (`allowed_prefixes`):** Anahtar yalnızca listedeki yolları kullanabilir, diğer bütün yollarda 403 alır. Eşleşme yönlendirmedeki kurallarla aynıdır: `/api` izni `/api-eski` yolunu açmaz, `..`, `%2e%2e` veya çift eğik çizgi ile izin dışına çıkılamaz.
- **CORS (`cors`):** Listedeki kaynaklardan gelen tarayıcı ön istekleri anahtarsız yanıtlanır ve yanıtlar o kaynaklara okunur işaretlenir. Servisin kendi `Access-Control-Allow-Origin` ve `Access-Control-Allow-Credentials` başlıklarının yerine buradaki ayar geçer. `*` ile `allow_credentials` birlikte kullanılamaz.
- **WebSocket (`websocket`):** El sıkışması anahtar, izin ve hız sınırı kontrolünden geçer, sonrasında veriler iki yönde olduğu gibi akar.
- **Yanlış anahtar sınırı (`failed_key_limit`):** Bir adres çok sayıda yanlış anahtar denerse 429 alır. Bu sürede o adresten gelen doğru anahtarlar da reddedilir, yoksa doğru tahmin yine belli olurdu.
- **Sağlık kontrolü (`health_check`):** Anahtarsız `GET /healthz` isteğine `{"status":"ok"}` döner. Yalnızca ağ geçidinin çalıştığını söyler, servisleri denemez. Anahtar taşıyan istekler her zamanki gibi yönlendirilir.

- **HTTPS (`tls`):** Sertifika zinciri ve anahtarı PEM dosyalarından okunur. Dosyalar yenilenince birkaç saniye içinde yeni bağlantılarda kullanılır. Yeni dosya bozuksa eskisi sürer.
- **https servis:** `upstream` değeri `https://` ile başlayabilir. Servisin sertifikası sistemdeki köklerle ve varsa `upstream_ca` dosyasıyla doğrulanır, doğrulama kapatılamaz.
- **Sağlık denetimi (`health_path`):** Her hedefe `health_interval_ms` arayla GET gönderilir. Üst üste `health_threshold` kez 2xx dışında yanıt veren hedef sona bırakılır, ilk başarılı yoklamada geri döner. Bütün hedefler kötüyse istek yine de denenir.
- **Yeniden deneme (`retries`):** Yalnızca gövdesiz GET, HEAD, OPTIONS ve TRACE istekleri, bağlantı koparsa veya 502, 503, 504 gelirse aynı hedefte yeniden denenir. Hepsi `upstream_timeout_ms` süresine sığmak zorundadır.
- **Devre kesici (`circuit_breaker`):** Üst üste `failures` kez bağlantı hatası, zaman aşımı veya 502, 503, 504 alan hedefe `open_ms` süresince istek gönderilmez. Sonra tek bir deneme isteği karar verir.
- **Yola özel ayarlar:** `rate_limit` (bütün anahtarların toplamına), `max_body_bytes`, `upstream_timeout_ms`, `stream_idle_timeout_ms`, `request_headers`, `response_headers`. Başlık kuralları `Host`, `X-API-Key`, `X-Forwarded-For` ve bağlantıya ait başlıklara dokunamaz.
- **Alan adı (`host`), sabit yanıt (`respond`), bakım (`maintenance`):** Üçünde de anahtar yine gerekir.
- **Son gün ve kota (`valid_until`, `quota`):** Günler UTC'ye göre değişir. Kullanım `usage_file` dosyasında anahtar adına göre tutulur. Dosya saniyede bir ve kapanırken, yarım kalmayacak şekilde yenilenir.
- **Önbellek (`cache`):** Yalnızca `Cache-Control: max-age` veya `s-maxage` taşıyan 200 yanıtları bellekte tutulur. Her anahtarın kopyası ayrıdır. `private`, `no-store`, `Set-Cookie` taşıyan yanıtlar ile `Authorization`, `Cookie`, `Range` taşıyan istekler önbelleğe girmez. Aynı yola gelen POST, PUT, DELETE gibi istekler kopyaları siler.
- **Ölçümler (`metrics_listen`):** `/metrics` adresinde Prometheus biçiminde istek sayısı, süre ve hedef durumu verilir. Anahtar istemez, bu yüzden yalnızca `127.0.0.1` gibi yerel bir adres kabul edilir.
- **JSON günlük (`access_log = "json"`):** Her istek tek satırlık JSON olur; zaman, istek kimliği, istemci adresi, anahtar adı ve yol içerir.

## Sınırlar

- Windows'ta testler GitHub'ın Windows Server 2022 makinesinde koşar, elle kullanılmadı. Testler programı Ctrl+Break ile durdurur; Ctrl+C, pencerenin kapanması ve `monitor` ekranı orada denenmedi. Windows hizmeti olarak kurulmaz.
- Kota dosyası Linux ve macOS'ta yalnızca sahibine açıktır. Windows'ta bulunduğu klasörün izinlerini alır; dosyada anahtar adları ve sayılar durur, anahtarın kendisi durmaz.
- macOS'ta yalnızca macOS 27.3, Apple M4 üzerinde, kaynaktan derlenip yerel servislerle denendi: komutlar, hata yanıtları, akış, WebSocket, CORS, ayarın ve sertifikanın yeniden okunması, kota dosyası, kapanma, IPv6 ve `monitor` ekranı. Gerçek bir terminal penceresi, herkese açık bir https servis, launchd ile sürekli çalıştırma ve uzun süreli yük denenmedi.
- Her istek iki açık dosya kullanabilir (istemci ve servis bağlantısı). macOS'ta program açık dosya sınırını `max_connections` değerine göre kendisi yükseltir, Linux'ta sınırı (`ulimit -n`) sizin ayarlamanız gerekebilir.
- macOS'ta `monitor` standart girdisi bir terminal değilse (`< /dev/null` gibi) açılmaz.
- Sertifika alınmaz veya yenilenmez (Let's Encrypt yoktur), dosyayı başka bir araç hazırlamalıdır. Tek sertifika kullanılır, alan adına göre sertifika seçilmez. İstemci sertifikası desteklenmez, sertifikanın bitiş tarihi için uyarı verilmez.
- TLS açılmazsa anahtarlar ağda açık gider. `127.0.0.1` dışında TLS'siz dinlerken program uyarı yazar.
- `openssl req -x509` ile üretilen sertifika varsayılan olarak CA sertifikasıdır ve https servis olarak reddedilir. Üretirken `-addext basicConstraints=critical,CA:FALSE` eklenmelidir.
- macOS'un kendi `openssl` programı (LibreSSL) eliptik eğri anahtarını varsayılan olarak TLS kitaplığının kabul etmediği bir biçimde yazar ve program `certificate` ile `private_key` birlikte kullanılamaz der. Üretirken `-pkeyopt ec_param_enc:named_curve` eklenmelidir.
- Yalnızca HTTP/1.1 desteklenir. HTTP/2, gRPC ve trailer başlıkları yoktur. WebSocket dışındaki protokol yükseltmeleri geçmez.
- Hız sınırı, önbellek ve ölçümler bellekte tutulur: program yeniden başlayınca sıfırlanır, birden fazla kopya arasında paylaşılmaz.
- Program çökerse veya zorla kapatılırsa son bir saniyenin kota sayımı kaybolabilir. Aynı `usage_file` iki kopya tarafından kullanılamaz.
- `failed_key_limit`, `trusted_proxies` yazılmadığında istemciyi bağlantının adresinden tanır. Başka bir vekil sunucunun arkasında bütün istemcileri birlikte engelleyebilir.
- `allowed_prefixes` yalnızca yola bakar: aynı yol birden çok alan adında varsa anahtar hepsinde kullanabilir. `host` tek bir ad alır, `*.example` gibi kalıplar yoktur.
- Gönderilmiş bir istek yeniden denenirken başka hedefe geçmez. TASK.md yalnızca hiç gönderilmemiş isteğin hedef değiştirmesine izin verir.
- Önbellek `Expires` ve `ETag` kullanmaz, süresi geçen kopyayı servise sorarak tazelemez. 1 MiB'tan büyük yanıtlar tutulmaz. Ayar yeniden okununca önbellek boşalır. Aynı anda gelen eş istekler birleştirilmez.
- Yanıt süresi yalnızca yol başına ölçülür, anahtar başına ölçülmez.
- `monitor` geçmişi saklamaz, yalnızca son saniyeyi gösterir. Sayılar bütün 4xx ve 5xx yanıtlarını kapsar, ağ geçidinin kendi yanıtları ile servisinkiler ayrılmaz.
- `strip_prefix` açıkken yalnızca `/` ile başlayan `Location` değerleri çevrilir. Tam adresler (`http://...`), çerez yolları ve sayfaların içindeki bağlantılar değişmez.
- `strip_prefix`, servisin ön ekten habersiz olduğunu varsayar. Servis yönlendirmelerine ön eki kendisi ekliyorsa istemciye iki kez eklenmiş yol gider (`/s/login` yerine `/s/s/login`). Böyle bir servis için `strip_prefix` kapatılmalı ya da servisin taban yolu ayarı boş bırakılmalıdır.
- CORS ayarı olmayan yollarda ve listede olmayan kaynaklarda tarayıcı ön istekleri 401 alır. İzin verilen kaynaklar için istek yöntemi ve başlıkları ayrıca kısıtlanamaz.
- Tarayıcılar WebSocket açarken `X-API-Key` gönderemez. Bu yüzden WebSocket yalnızca başlık ekleyebilen istemcilerle kullanılabilir.
- Sessiz kalan WebSocket bağlantısı `upstream_timeout_ms` ile `stream_idle_timeout_ms` toplamı kadar sonra kapanır, ping gönderilmesi yeterlidir. Program kapanırken açık WebSocket bağlantıları beklenmez.
- Boşta kalan keep-alive bağlantıları 15 saniye sonra kapatılır.
- İsteği gönderip yazma yönünü kapatan istemciler (bazı `nc` sürümleri gibi) ayrılmış sayılır ve yanıt alamayabilir.
- Anahtarın `name` alanı günlükte görünür, oraya gizli bir değer yazılmamalıdır.
- `health_path` yazılmazsa bir hedefin ulaşılamadığı ancak ona istek gönderilirken anlaşılır, bağlantıyı kabul edip hata döndüren hedef sırada kalır. Oturum bağlama yoktur.
- `upstream_timeout_ms` istek gövdesinin gönderilmesini de kapsar. Yavaş ve büyük yüklemeler için artırılması gerekir.
- Servis gövdeyi okumadan yanıt verip bağlantıyı kapatırsa istemci servisin yanıtı yerine 502 görebilir.
- Tamamen durmayıp çok yavaş ilerleyen istemciler için toplam süre sınırı yoktur, yalnızca `max_connections` ile sınırlanırlar.
- `trusted_proxies` yazılmazsa gelen `X-Forwarded-For` servise olduğu gibi geçer. Değere güvenilip güvenilmeyeceğini servis kendisi belirlemelidir. Ağ geçidinin eklediği adres her zaman sondakidir.
- Özetler tuzsuz SHA-256'dır. Rastgele üretilmiş uzun anahtarlar için uygundur, tahmin edilebilir parolalar için uygun değildir.

## Lisans

[Apache-2.0](LICENSE). Programın içindeki kitaplıkların lisansları [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) dosyasındadır. Güvenlik açıklarını [SECURITY.md](SECURITY.md) dosyasındaki yolla bildirebilirsiniz.
