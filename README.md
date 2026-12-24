# citadel-gateway

HTTP servislerinin önünde duran küçük bir ağ geçidi. Gelen isteğin API anahtarını ve yol iznini kontrol eder, anahtar başına hız sınırı uygular ve isteği yoluna göre doğru servise iletir. Bir yolun birden çok hedefi olabilir. İstek ve yanıt gövdeleri belleğe toplanmadan akar.

## Çalıştırma

Rust'ın güncel kararlı sürümü yeterlidir.

```sh
cargo build --release
```

Yeni bir anahtar üretip özetini şöyle alabilirsiniz. Anahtar standart girdiden okunduğu için kabuk geçmişine ve süreç listesine düşmez:

```sh
umask 077
openssl rand -hex 32 > anahtar.txt
./target/release/citadel-gateway hash-key < anahtar.txt
```

Çıkan özeti yapılandırma dosyasındaki `sha256` alanına yazabilirsiniz. Bütün ayarlar [gateway.example.toml](gateway.example.toml) dosyasında açıklamalarıyla bulunur. En kısa hali:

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

Örnek yapılandırmayı bir dosya sunucusuyla deneyebilirsiniz. Dosyalar ayrı bir dizinden sunulur, böylece `anahtar.txt` dışarı açılmaz:

```sh
mkdir -p site
echo merhaba > site/a.txt
python3 -m http.server 9002 --bind 127.0.0.1 -d site &
./target/release/citadel-gateway gateway.example.toml &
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
listening on http://127.0.0.1:8080
200 GET /api/files/a.txt client=ornek 4ms
401 GET /api/files/a.txt client=- 0ms
429 GET /api/files/a.txt client=ornek 0ms
```

Ayarı değiştirdikten sonra programı kapatmadan yeniden okutabilirsiniz:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

Yeni ayar geçerliyse `config reloaded` yazılır. Bozuksa hata yazılır ve eski ayar sürer. Açık bağlantılar kopmaz, süren istekler başladıkları ayarla biter ve hız sınırı sayaçları sıfırlanmaz. `listen` ve `max_connections` yalnızca yeniden başlatınca değişir. Program bir terminalde çalışıyorsa terminal penceresi kapanınca o da kapanır.

Ctrl-C veya `SIGTERM` gelince yeni bağlantı alınmaz, süren isteklere `shutdown_timeout_ms` kadar süre tanınır ve program kapanır. İkinci bir sinyal bu süreyi beklemeden kapatır.

Çıkış kodları: 0 başarılı, 1 çalışma veya yapılandırma hatası, 2 yanlış kullanım. Sürümü `--version` ile görebilirsiniz.

Günlükteki süre, isteğin alınmasından yanıt başlıklarının hazır olmasına kadar geçer. Gövdenin aktarımı bu süreye dahil değildir.

## Nasıl çalışır

Her istek sırayla şu adımlardan geçer:

1. **Anahtar:** `X-API-Key` değerinin SHA-256 özeti, kayıtlı bütün özetlerle sabit zamanda karşılaştırılır. Yapılandırmada yalnızca özet durur.
2. **Hız sınırı:** Her anahtarın kendi jeton kovası vardır. `burst` kadar istek bir anda geçebilir, kova saniyede `requests_per_second` hızıyla dolar.
3. **Yönlendirme:** Eşleşen en uzun ön ek kazanır. `/users`, `/users/1` yolunu kapsar ama `/users-old` yolunu kapsamaz. İçinde `..` bulunan yollar (`%2e%2e`, `%252e%252e` ve `..;` gibi biçimleri dahil) reddedilir. Eşleştirmede yüzde kodlamasının farklı yazılışları eşit sayılır: `/ürün` ön eki `/%C3%BCr%C3%BCn` ve `/%c3%bcr%c3%bcn` yollarını da kapsar. Servise istemcinin yazdığı hali gider.
4. **Hedef seçimi:** `upstreams` listesindeki hedefler sırayla kullanılır. Bağlantı kurulamayan hedef 10 saniye sona bırakılır. İstek yalnızca hiç gönderilmemişse başka hedefte denenir, böylece bir işlem iki kez yapılmaz.
5. **İletme:** Yalnızca tek bağlantıyı ilgilendiren başlıklar (`Connection`, `Transfer-Encoding`, `Upgrade` ve benzerleri) iki yönde de ayıklanır. `X-API-Key` silinir, `Host` hedef servise göre yazılır, istemcinin adresi `X-Forwarded-For` başlığına eklenir. `strip_prefix` açıksa servisin `Location: /dizin/` gibi yönlendirmelerine ön ek geri eklenir.

HTTP ayrıştırmasını `hyper` yapar.

Ağ geçidinin kendi yanıtları `{"error":"..."}` biçimindedir:

| Kod | Anlamı |
| --- | --- |
| 400 | Yolda `..` var veya gövde bozuk |
| 401 | Anahtar yok, yanlış veya birden fazla |
| 403 | Anahtarın bu yola izni yok |
| 404 | Yola uyan kural yok |
| 408 | İstemci gövdeyi zamanında göndermedi |
| 413 | Gövde `max_body_bytes` sınırını aşıyor |
| 429 | Hız sınırı veya yanlış anahtar sınırı doldu; `Retry-After` kaç saniye bekleneceğini söyler |
| 431 | İstek satırı ve başlıklar 64 KB'ı veya 100 başlığı aşıyor (gövdesiz yanıt) |
| 502 | Servise ulaşılamadı veya yanıtı bozuk |
| 504 | Servis `upstream_timeout_ms` içinde yanıta başlamadı veya bağlantı isteğine en çok 3 saniye içinde karşılık vermedi |

Yanıt akmaya başladıktan sonra servis `stream_idle_timeout_ms` boyunca susarsa bağlantı kesilir. Durum kodu gönderilmiş olduğu için istemci bunu yarım kalmış yanıt olarak görür.

İstemci bağlantısında `upstream_timeout_ms` ile `stream_idle_timeout_ms` toplamı kadar süre tek bayt bile ilerlemezse bağlantı kapatılır. Böylece yüklemeyi yarıda bırakan veya yanıtı okumayan bir istemci bağlantı yerini süresiz tutamaz.

Yapılandırma hataları satır numarasını ve bilinen alan adını söyler. Yanlış yere yazılmış bir anahtar ekrana düşmesin diye dosyadaki değerler ve tanınmayan adlar yazılmaz.

Kodun düzeni:

| Dosya | Görevi |
| --- | --- |
| `server.rs`, `connections.rs`, `client_stream.rs` | Bağlantıları kabul etme ve düzgün kapatma |
| `proxy.rs` | Bir isteğin izlediği yol |
| `keys.rs`, `rate_limit.rs`, `routes.rs`, `targets.rs`, `headers.rs` | Yukarıdaki beş adım |
| `cors.rs`, `websocket.rs`, `failed_keys.rs` | İsteğe bağlı özellikler |
| `live.rs`, `signals.rs` | Ayarı yeniden okuma ve sinyaller |
| `body.rs` | Akan gövdelerde boyut ve sessizlik sınırı |
| `reply.rs`, `log.rs`, `config.rs` | Hata yanıtları, günlük, yapılandırma |

Testleri `cargo test` ile çalıştırabilirsiniz. Uçtan uca testler derlenen programı başlatır ve yerel sahte servislerle konuşur, dış internete çıkmaz.

### İsteğe bağlı özellikler

Hepsi [gateway.example.toml](gateway.example.toml) dosyasında örnekleriyle bulunur. Yazılmadıklarında kapalıdırlar, yalnızca `/healthz` varsayılan olarak açıktır.

- **Yol izni (`allowed_prefixes`):** Anahtar yalnızca listedeki yolları kullanabilir, diğer bütün yollarda 403 alır. Eşleşme yönlendirmedeki kurallarla aynıdır: `/api` izni `/api-eski` yolunu açmaz, `..`, `%2e%2e` veya çift eğik çizgi ile izin dışına çıkılamaz.
- **CORS (`cors`):** Listedeki kaynaklardan gelen tarayıcı ön istekleri anahtarsız yanıtlanır ve yanıtlar o kaynaklara okunur işaretlenir. Servisin kendi `Access-Control-Allow-Origin` ve `Access-Control-Allow-Credentials` başlıklarının yerine buradaki ayar geçer. `*` ile `allow_credentials` birlikte kullanılamaz.
- **WebSocket (`websocket`):** El sıkışması anahtar, izin ve hız sınırı kontrolünden geçer, sonrasında veriler iki yönde olduğu gibi akar.
- **Yanlış anahtar sınırı (`failed_key_limit`):** Bir adres çok sayıda yanlış anahtar denerse 429 alır. Bu sürede o adresten gelen doğru anahtarlar da reddedilir, yoksa doğru tahmin yine belli olurdu.
- **Sağlık kontrolü (`health_check`):** Anahtarsız `GET /healthz` isteğine `{"status":"ok"}` döner. Yalnızca ağ geçidinin çalıştığını söyler, servisleri denemez. Anahtar taşıyan istekler her zamanki gibi yönlendirilir.

## Sınırlar

- **macOS'ta denenmedi.** Geliştirme Linux'ta yapıldı. Kod `aarch64-apple-darwin` hedefi için `cargo clippy` denetiminden geçti, ancak Mac'te bağlanıp çalıştırılmadı. Platforma özgü kod yoktur.
- TLS yoktur: istemciler `http://` ile bağlanır, servisler de yalnızca `http://` olabilir. Anahtarlar açık gittiği için `127.0.0.1` dışında dinlerken önüne TLS sonlandıran bir sunucu koymanız gerekir. Program bu durumda uyarı yazar.
- Yalnızca HTTP/1.1 desteklenir. HTTP/2, gRPC ve trailer başlıkları yoktur. WebSocket dışındaki protokol yükseltmeleri geçmez.
- Hız sınırı bellekte tutulur: program yeniden başlayınca sıfırlanır, birden fazla kopya arasında paylaşılmaz.
- `failed_key_limit` istemciyi bağlantının adresinden tanır, `X-Forwarded-For` değerine bakmaz. Başka bir vekil sunucunun arkasında bütün istemcileri birlikte engelleyebilir.
- Ayar dosyası kendiliğinden izlenmez, yeniden okumak için `SIGHUP` gönderilmelidir.
- `strip_prefix` açıkken yalnızca `/` ile başlayan `Location` değerleri çevrilir. Tam adresler (`http://...`), çerez yolları ve sayfaların içindeki bağlantılar değişmez.
- `strip_prefix`, servisin ön ekten habersiz olduğunu varsayar. Servis yönlendirmelerine ön eki kendisi ekliyorsa istemciye iki kez eklenmiş yol gider (`/s/login` yerine `/s/s/login`). Böyle bir servis için `strip_prefix` kapatılmalı ya da servisin taban yolu ayarı boş bırakılmalıdır.
- CORS ayarı olmayan yollarda ve listede olmayan kaynaklarda tarayıcı ön istekleri 401 alır. İzin verilen kaynaklar için istek yöntemi ve başlıkları ayrıca kısıtlanamaz.
- Tarayıcılar WebSocket açarken `X-API-Key` gönderemez. Bu yüzden WebSocket yalnızca başlık ekleyebilen istemcilerle kullanılabilir.
- Sessiz kalan WebSocket bağlantısı `upstream_timeout_ms` ile `stream_idle_timeout_ms` toplamı kadar sonra kapanır, ping gönderilmesi yeterlidir. Program kapanırken açık WebSocket bağlantıları beklenmez.
- Boşta kalan keep-alive bağlantıları 15 saniye sonra kapatılır.
- İsteği gönderip yazma yönünü kapatan istemciler (bazı `nc` sürümleri gibi) ayrılmış sayılır ve yanıt alamayabilir.
- Anahtarın `name` alanı günlükte görünür, oraya gizli bir değer yazılmamalıdır.
- Hedefler düzenli aralıklarla yoklanmaz. Bir hedefin ulaşılamadığı ancak ona istek gönderilirken anlaşılır, bağlantıyı kabul edip hata döndüren hedef sırada kalır. Ağırlık ve oturum bağlama yoktur.
- `upstream_timeout_ms` istek gövdesinin gönderilmesini de kapsar. Yavaş ve büyük yüklemeler için artırılması gerekir.
- Servis gövdeyi okumadan yanıt verip bağlantıyı kapatırsa istemci servisin yanıtı yerine 502 görebilir.
- Tamamen durmayıp çok yavaş ilerleyen istemciler için toplam süre sınırı yoktur, yalnızca `max_connections` ile sınırlanırlar.
- Gelen `X-Forwarded-For` değerine güvenilip güvenilmeyeceğini servis kendisi belirlemelidir. Ağ geçidinin eklediği adres her zaman sondakidir.
- Özetler tuzsuz SHA-256'dır. Rastgele üretilmiş uzun anahtarlar için uygundur, tahmin edilebilir parolalar için uygun değildir.
