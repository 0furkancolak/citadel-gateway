<div align="center">

<img src="assets/logo/logo.svg" width="112" alt="Citadel Gateway logosu">

<h1>Citadel Gateway</h1>

HTTP servisleri için küçük bir API ağ geçidi: API anahtarını denetler, hız sınırını uygular ve isteği yoluna göre doğru servise iletir.

[Web sitesi](https://citadel-gateway.nafru.com/) | [İndirme](https://github.com/0furkancolak/citadel-gateway/releases/latest) | [Destek](https://github.com/sponsors/nafrucom)

[English](README.md) | Türkçe | [Deutsch](README.de.md)

[![Son sürüm](https://img.shields.io/github/v/release/0furkancolak/citadel-gateway)](https://github.com/0furkancolak/citadel-gateway/releases/latest)
[![CI durumu](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml/badge.svg)](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml)
[![Lisans: Apache-2.0](https://img.shields.io/badge/licence-Apache--2.0-blue)](LICENSE)

</div>

![Citadel Gateway'in terminaldeki izleme ekranı: her yol ve anahtar için saniyedeki istek, toplam ve hata sayısı, ayrıca hedeflerin durumu](docs/ekran.png)

## Neden

Birkaç HTTP servisiniz var ve artık hepsine API anahtarı, hız sınırı ve günlük gerekiyor. Bunları her servise ayrı ayrı yazmak aynı işi tekrar tekrar yapmak demektir. Büyük bir ağ geçidi ise başlı başına işletilmesi gereken bir sistemdir.

Citadel Gateway bu işi servislerin önünde bir kez yapar. Tek program ve tek TOML dosyasıdır. Anahtarı denetler, sınırları uygular ve isteği doğru servise iletir. İstek ve yanıt gövdeleri belleğe toplanmadan akar.

## Özellikler

- **Anahtarın kendisi saklanmaz.** Ayar dosyasında yalnızca SHA-256 özeti durur. Her anahtara izinli yollar, son kullanma günü, ayrı hız sınırı, günlük veya aylık kota verilebilir.
- **Yola ve alan adına göre yönlendirme.** Bir yolun birden çok ağırlıklı hedefi olabilir.
- **Yanıt vermeyen hedef atlanır.** Her yol için sağlık denetimi, sınırlı yeniden deneme ve devre kesici açılabilir.
- **HTTPS**, hem istemci tarafında hem servis tarafında. Yenilenen sertifika dosyası yeniden başlatmadan kullanılır.
- **Durmadan yeni ayara geçiş**, `SIGHUP` ile veya dosya değişince. Bozuk ayar hiçbir şeyi değiştirmez.
- **WebSocket, CORS, başlık kuralları, sabit yanıt, bakım kipi ve yanıt önbelleği** gerektiğinde açılır, yazılmadıkça kapalıdır.
- **Metin veya JSON günlük, Prometheus ölçümleri ve canlı terminal ekranı.**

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

**Kurulum dosyaları ve arşivler** [son sürümün sayfasındadır](https://github.com/0furkancolak/citadel-gateway/releases/latest):

| Sistem | Dosya |
| --- | --- |
| Windows (x86_64) | `-setup.exe` |
| Debian ve Ubuntu (x86_64) | `.deb` |
| Diğer Linux sistemleri (x86_64, glibc 2.35 veya yenisi) | `.tar.gz` |

Mac paketi imzalı ve Apple onaylıdır. Windows dosyaları imzasızdır, elle indirilen dosya açılırken Windows uyarır. İndirilen dosyayı aynı sayfadaki `SHA256SUMS` ile karşılaştırabilirsiniz.

**Kaynaktan**, Rust'ın güncel kararlı sürümü ve bir C derleyicisi ile:

```sh
git clone https://github.com/0furkancolak/citadel-gateway
cd citadel-gateway
cargo install --locked --path .
```

## Hızlı başlangıç

Önce bir anahtar üretilir. Anahtar bir kez gösterilir ve hiçbir yere yazılmaz:

```sh
citadel-gateway new-key mobile
```

Ekrana yazılan özet, servisinize giden yolla birlikte `gateway.toml` dosyasına konur:

```toml
# yalnızca monitor komutu için gerekir
metrics_listen = "127.0.0.1:9464"

[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "<new-key çıktısındaki özet>"

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

Ayarı denetleyip ağ geçidini başlatabilir, ikinci bir terminalden istek gönderebilirsiniz:

```sh
citadel-gateway check gateway.toml           # ayardaki yanlışı açıklar
citadel-gateway routes gateway.toml          # hangi yolun nereye gittiğini gösterir
citadel-gateway gateway.toml                 # 127.0.0.1:8080 adresini dinler
citadel-gateway monitor 127.0.0.1:9464       # canlı ekran, q ile kapanır
curl -H 'X-API-Key: cgw_...' http://127.0.0.1:8080/api/files/a.txt
```

Ayar değişince çalışan ağ geçidine yeniden okutabilirsiniz:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

Windows'ta `SIGHUP` yoktur, orada ayara `watch_config = true` yazılabilir.

## Sınırlar

- **`tls` ayarlanmazsa anahtarlar ağda açık gider.** Başka bir adres yazılmadıkça ağ geçidi `127.0.0.1` dinler, TLS'siz dışa açılırsa uyarı yazar.
- Özetler tuzsuz SHA-256'dır. `new-key` ile üretilenler gibi uzun ve rastgele anahtarlara uygundur, tahmin edilebilir parolalara uygun değildir.
- Yalnızca HTTP/1.1 vardır. HTTP/2, HTTP/3 ve gRPC yoktur.
- Sertifika almaz, dosyaları başka bir araç yenilemelidir.
- Hız sınırı, önbellek ve ölçümler bellekte durur. Yeniden başlatınca sıfırlanır ve kopyalar arasında paylaşılmaz. Program çökerse son bir saniyenin kota sayımı kaybolabilir.
- Başka bir vekil sunucunun arkasında `trusted_proxies` yazılmalıdır, yoksa `failed_key_limit` bütün istemcileri birlikte engelleyebilir.
- macOS'ta tek makinede, yerel servislerle denendi. Herkese açık bir https servis, launchd ve uzun süreli yük denenmedi. Mac paketinin Intel bölümü yalnızca Rosetta ile açılıp sürümüne bakılarak denendi, gerçek bir Intel Mac'te kullanılmadı.
- Windows'ta yalnızca otomatik testler koştu, elle kullanılmadı. Ctrl+C, pencerenin kapanması ve `monitor` ekranı orada denenmedi.

Ayrıntılar [tam listededir](docs/usage.tr.md#sınırlar).

## Belgeler

- [Kullanım kılavuzu](docs/usage.tr.md): bütün komutlar, isteğe bağlı özellikler, hata kodları ve bir isteğin izlediği yol
- [gateway.example.toml](gateway.example.toml): Türkçe açıklamalarıyla bütün ayarlar
- [CHANGELOG.md](CHANGELOG.md): sürümlerdeki değişiklikler

## Katkı

Hataları ve eksik bulduklarınızı [issue](https://github.com/0furkancolak/citadel-gateway/issues) olarak yazabilirsiniz. Pull request göndermeden önce testleri çalıştırabilirsiniz:

```sh
cargo test
```

Güvenlik açıkları herkese açık issue olarak yazılmamalıdır, özel bildirim yolu [SECURITY.md](SECURITY.md) dosyasındadır. Diğer konular için [Nafru iletişim sayfasını](https://nafru.com/tr/iletisim) kullanabilirsiniz.

## Destek

Citadel Gateway ücretsizdir ve destek olsanız da olmasanız da bütün özellikleri ücretsiz kalır. İşinize yarıyorsa çalışmayı [GitHub Sponsors](https://github.com/sponsors/nafrucom) üzerinden destekleyebilirsiniz.

## Lisans

[Apache-2.0](LICENSE). Programın içindeki kitaplıkların lisansları [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt) dosyasındadır.
