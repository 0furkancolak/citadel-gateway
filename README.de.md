<div align="center">

<img src="assets/logo/logo.svg" width="112" alt="Citadel Gateway Logo">

<h1>Citadel Gateway</h1>

Ein kleines API-Gateway für HTTP-Dienste: Es prüft API-Schlüssel, begrenzt Anfragen und leitet sie nach Pfad an den richtigen Dienst weiter.

[Website](https://citadel-gateway.nafru.com/en/) | [Download](https://github.com/0furkancolak/citadel-gateway/releases/latest) | [Sponsor](https://github.com/sponsors/nafrucom)

[English](README.md) | [Türkçe](README.tr.md) | Deutsch

[![Aktuelle Version](https://img.shields.io/github/v/release/0furkancolak/citadel-gateway)](https://github.com/0furkancolak/citadel-gateway/releases/latest)
[![CI-Status](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml/badge.svg)](https://github.com/0furkancolak/citadel-gateway/actions/workflows/ci.yml)
[![Lizenz: Apache-2.0](https://img.shields.io/badge/licence-Apache--2.0-blue)](LICENSE)

</div>

![Die Monitoransicht von Citadel Gateway im Terminal: Anfragen pro Sekunde, Summen und Fehler für jede Route und jeden Schlüssel sowie der Zustand der Ziele](docs/ekran.png)

## Warum

Sie betreiben ein paar HTTP-Dienste, und nun braucht jeder davon API-Schlüssel, Anfragelimits und ein Protokoll. Das in jeden Dienst einzubauen heißt, dieselbe Arbeit mehrfach zu machen. Ein großes Gateway ist dagegen ein eigenes System, das betrieben werden will.

Citadel Gateway erledigt diese Arbeit einmal, vor den Diensten. Es ist ein Programm mit einer TOML-Datei. Es prüft den Schlüssel, wendet die Limits an und reicht die Anfrage an den richtigen Dienst weiter. Die Inhalte von Anfragen und Antworten werden durchgereicht und nicht im Arbeitsspeicher gesammelt.

## Funktionen

- **Schlüssel bleiben geheim.** In der Konfiguration steht nur ein SHA-256-Hash. Jeder Schlüssel kann erlaubte Pfade, einen letzten Gültigkeitstag, ein eigenes Limit und ein Tages- oder Monatskontingent haben.
- **Weiterleitung nach Pfad und Domain**, mit mehreren gewichteten Zielen pro Route.
- **Ziele, die nicht antworten, werden übersprungen.** Health Checks, begrenzte Wiederholungen und ein Circuit Breaker lassen sich für jede Route einschalten.
- **HTTPS** zu den Clients und zu den Diensten. Erneuerte Zertifikatsdateien werden ohne Neustart übernommen.
- **Neue Einstellungen ohne Unterbrechung**, per `SIGHUP` oder sobald sich die Datei ändert. Eine fehlerhafte Konfiguration ändert nichts.
- **WebSocket, CORS, Header-Regeln, feste Antworten, Wartungsmodus und ein Antwort-Cache** stehen bereit und sind aus, bis Sie sie einschalten.
- **Protokoll als Text oder JSON, Prometheus-Metriken und eine Live-Ansicht im Terminal.**

## Installation

**macOS und Linux** mit [Homebrew](https://brew.sh). Das Mac-Paket läuft auf Apple Silicon und Intel:

```sh
brew install 0furkancolak/tap/citadel-gateway
```

**Windows** mit [Scoop](https://scoop.sh):

```powershell
scoop bucket add 0furkancolak https://github.com/0furkancolak/scoop-bucket
scoop install citadel-gateway
```

**Installationsprogramme und Archive** stehen auf der [Seite der aktuellen Version](https://github.com/0furkancolak/citadel-gateway/releases/latest):

| System | Datei |
| --- | --- |
| Windows (x86_64) | `-setup.exe` oder `.zip` |
| Debian und Ubuntu (x86_64) | `.deb` |
| Andere Linux-Systeme (x86_64, glibc 2.35 oder neuer) | `.tar.gz` |
| macOS (Apple Silicon und Intel) | `.zip` |

Das Mac-Paket ist signiert und von Apple freigegeben. Die Windows-Dateien sind nicht signiert, deshalb warnt Windows beim Öffnen einer von Hand heruntergeladenen Datei. Mit `SHA256SUMS` auf derselben Seite können Sie einen Download prüfen.

**Aus dem Quellcode** mit dem aktuellen stabilen Rust und einem C-Compiler:

```sh
git clone https://github.com/0furkancolak/citadel-gateway
cd citadel-gateway
cargo install --locked --path .
```

## Schnellstart

Erzeugen Sie einen Schlüssel. Er wird einmal angezeigt und nirgends gespeichert:

```sh
citadel-gateway new-key mobile
```

Tragen Sie den ausgegebenen Hash zusammen mit einer Route zu Ihrem Dienst in `gateway.toml` ein:

```toml
# nur für den Befehl monitor nötig
metrics_listen = "127.0.0.1:9464"

[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "<Hash aus der Ausgabe von new-key>"

[[routes]]
prefix = "/api/files"
upstream = "http://127.0.0.1:9002"
strip_prefix = true
```

Prüfen Sie die Konfiguration, starten Sie das Gateway und senden Sie aus einem zweiten Terminal eine Anfrage:

```sh
citadel-gateway check gateway.toml           # erklärt Fehler in der Konfiguration
citadel-gateway routes gateway.toml          # zeigt, welcher Pfad wohin führt
citadel-gateway gateway.toml                 # lauscht auf 127.0.0.1:8080
citadel-gateway monitor 127.0.0.1:9464       # Live-Ansicht, q schließt sie
curl -H 'X-API-Key: cgw_...' http://127.0.0.1:8080/api/files/a.txt
```

Nach einer Änderung liest das laufende Gateway die Konfiguration neu ein:

```sh
kill -HUP "$(pgrep -x citadel-gateway)"
```

Unter Windows gibt es kein `SIGHUP`. Setzen Sie dort `watch_config = true`.

## Grenzen

- **Ohne `tls` gehen die Schlüssel unverschlüsselt durchs Netz.** Das Gateway lauscht auf `127.0.0.1`, solange Sie keine andere Adresse wählen, und warnt, wenn es ohne TLS für andere erreichbar ist.
- Die Hashes sind SHA-256 ohne Salt. Das passt für lange Zufallsschlüssel wie die von `new-key`, nicht für erratbare Passwörter.
- Nur HTTP/1.1. HTTP/2, HTTP/3 und gRPC gibt es nicht.
- Zertifikate holt es nicht selbst. Ein anderes Werkzeug muss die Dateien erneuern.
- Limits, Cache und Metriken liegen im Arbeitsspeicher. Sie gehen beim Neustart verloren und werden nicht zwischen Kopien geteilt. Bei einem Absturz können die Kontingentzähler etwa der letzten Sekunde fehlen.
- Hinter einem anderen Proxy muss `trusted_proxies` gesetzt sein, sonst kann `failed_key_limit` alle Clients gemeinsam sperren.
- Unter macOS wurde es auf einem Rechner mit lokalen Diensten ausprobiert. Ein öffentlicher https-Dienst, launchd und lange Last wurden nicht getestet. Die Intel-Hälfte des Mac-Pakets lief nur unter Rosetta.
- Unter Windows liefen nur die automatischen Tests, von Hand hat es dort niemand benutzt. Strg+C, das Schließen des Fensters und die Ansicht `monitor` wurden dort nicht getestet.

Die [vollständige Liste](docs/usage.md#limits) (auf Englisch) nennt weitere Einzelheiten.

## Dokumentation

- [Referenz](docs/usage.md) (auf Englisch): alle Befehle, optionale Funktionen, Fehlercodes und der Weg einer Anfrage
- [gateway.example.toml](gateway.example.toml): alle Einstellungen, mit türkischen Kommentaren
- [CHANGELOG.md](CHANGELOG.md): Änderungen in jeder Version

## Mitarbeit

Sie haben einen Fehler gefunden oder vermissen etwas? Eröffnen Sie ein [Issue](https://github.com/0furkancolak/citadel-gateway/issues). Führen Sie vor einem Pull Request die Tests aus:

```sh
cargo test
```

Melden Sie Sicherheitslücken bitte nicht in einem öffentlichen Issue. Der vertrauliche Weg steht in [SECURITY.md](SECURITY.md). Für alles andere gibt es die [Kontaktseite von Nafru](https://nafru.com/de/kontakt).

## Unterstützung

Citadel Gateway ist kostenlos, und alle Funktionen bleiben es, ob Sie das Projekt unterstützen oder nicht. Wenn es Ihnen nützt, können Sie die Arbeit über [GitHub Sponsors](https://github.com/sponsors/nafrucom) unterstützen.

## Lizenz

[Apache-2.0](LICENSE). Die Lizenzen der enthaltenen Bibliotheken stehen in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
