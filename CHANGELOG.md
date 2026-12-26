# Değişiklikler

## 0.2.0

- Lisans MIT yerine Apache-2.0
- Windows için kurulum programı, Debian ve Ubuntu için `.deb` paketi
- Mac paketi Intel işlemcili Mac'lerde de çalışır
- Windows (x86_64) paketi
- Homebrew ve Scoop ile kurulum

## 0.1.0

İlk sürüm.

- Yol ön ekine ve alan adına göre yönlendirme, ağırlıklı birden çok hedef, sağlık denetimi, sınırlı yeniden deneme ve devre kesici
- Özeti saklanan API anahtarları, yol izni, son kullanma günü, günlük ve aylık kota
- Anahtara ve yola özel hız sınırı, yanlış anahtar sınırı, IP izin ve red listeleri, güvenilen vekiller
- HTTPS ile dinleme, https servisler, yenilenen sertifikayı kapanmadan okuma
- WebSocket, CORS, başlık kuralları, sabit yanıt, bakım kipi ve yanıt önbelleği
- Metin veya JSON günlük, `X-Request-Id`, Prometheus ölçümleri ve canlı `monitor` ekranı
- `SIGHUP` ile veya dosya değişince ayarı yeniden okuma, düzgün kapanma
- `check`, `routes`, `new-key` ve `hash-key` komutları
