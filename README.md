# AI Toolchain Manager

Yapay zekâ kodlama ajanları (Claude Code, Antigravity) için geliştirici araçlarını **ileride** kurmayı, yapılandırmayı, güncellemeyi ve yönetmeyi hedefleyen bir masaüstü uygulaması (Tauri 2 + Rust + React/TypeScript + SQLite).

> **Not: bu durum satırı Phase 3D-0'dan kalmadır; sonraki aşamaların (Phase 3D-6, PRODUCT-01…06, CATALOG-01) kapsamı için aşağıdaki özellik tablosuna ve `docs/` altındaki aşama belgelerine bakın. Bu not yeni bir sürüm veya aşama iddiası değildir.**
>
> **Durum: Phase 3D-0 — geliştirme aşaması. Uygulama yayın için hazır DEĞİLDİR.** Bugün hiçbir araç kurmaz, indirmez, çalıştırmaz veya güncellemez; ajan ayarlarını değiştirmez; araç kurulumu için ağ kullanmaz; ECE GitHub CI kanıt denetimi ise kullanıcı tıklamasıyla salt-okunur HTTPS kullanır ve WebView2 çalışma zamanı ayrıca ağ bağlantıları oluşturabilir. Yalnızca **salt okunur** işler yapar; kurulum yaşam döngüsünün (kur/güncelle/kaldır/geri al/çökme kurtarma) dürüst biçimde yapılabildiği, **yalnızca sentetik test dizinlerinde** ve **hiçbir düğmeye/komuta bağlı olmadan** kanıtlandı. Phase 3B/3C yalnızca araştırma, tasarım, yalıtılmış test kipli bağdaştırıcı ve çalıştırmasız doğrulama içerir (gerçek kurulum yoktur; jq dahil hiçbir üçüncü taraf program indirilmedi): dosya sahipliği sertleştirmesi (Issue #14), güvenilir kaynak kanıtı karşılaştırması, pilot aday seçimi, arşiv/açma şartnamesi ve gerçek onay tasarımı. İmzalı bir dağıtım paketi, otomatik güncelleyici veya kurucu henüz yoktur.

Bu proje bir kullanıcı (programcı olmayan bir kişi) tarafından, bağımsız bir "Red Team" incelemesi eşliğinde adım adım geliştirilir. Her aşama ayrı raporlanır; hiçbir aşama bir önceki aşamanın yetkisini genişletmez.

## Bugün neler yapabilirsiniz?

| Özellik | Ne yapar | Ne yapmaz |
| --- | --- | --- |
| Araç Kütüphanesi | **23 hazır kayıtlı aday** (araç/eklenti/kaynak) için künye bilgisi — bunların hiçbiri test edilmiş araç değildir; hepsi yayıncının kendi beyanından alınmış, incelenmemiş (`unreviewed`/karantina) kayıtlardır. Son dokuzu (Microsoft Playwright, Apify MCP Server, Exa MCP Server — CATALOG-01, Issue #26; Playwright CLI ve Playwright MCP — CATALOG-02, Issue #27; Understand Anything, Claude-Mem, Karpathy’den esinlenmiş yönergeler ve Ruflo — CATALOG-03, Issue #28; Claude-Mem ve Ruflo karantinadadır, çalıştırma yetkisi kapalıdır) yalnızca sabitlenmiş bir commit'ten okunan künyedir; uyumluluk etiketleri "yayıncı beyan etti" veya "bilinmiyor"dur. Katalog sayfasındaki "Playwright seçenekleri" bölümü üç Playwright adayını (CLI + Skills, Test / Library, MCP) karşılaştırır ve seçtiğiniz proje + işletim sistemi + ajan yüzeyiyle matrisi açar; hiçbir şey kurmaz, kaydetmez veya etkinleştirmez. GitHub bağlantısı ekleyerek aday kayıt oluşturma | Bağlantıdaki hiçbir şeyi indirmez veya çalıştırmaz; yayıncının README'sindeki komutlar asla uygulanmaz |
| Projeler ve **Proje Araç Matrisi** | Örnek projeler ve takma adlı proje kayıtları; seçtiğiniz proje + işletim sistemi + ajan yüzeyi için her katalog aracını uyumluluk, lisans ve sınırlamalarıyla yan yana gösterir ve tercihinizi ("kullanmak istiyorum / ertele / reddet / kapalı tut") kaydeder; Öneriler ve Araç Kütüphanesi sayfalarından aynı hedefle açılabilir; MCP sunucusu kayıtlarında **salt okunur “Değişiklik önizle”** (proje MCP yapılandırma dosyasının — Claude Code için `.mcp.json`, Antigravity IDE için `.agents/mcp_config.json` — nasıl değişeceğini yalnızca sizin yapıştırdığınız metin üzerinden gösterir; gözden geçirilmiş bildirim yalnızca **Exa MCP Server × Claude Code `.mcp.json`** için vardır (CONFIG-02A, Issue #38: `{"type":"http","url":"https://mcp.exa.ai/mcp"}`, yalnızca metin taslağı — çalışma zamanı doğrulanmadı, bağımsız inceleme bekliyor, ekranda “Yalnızca yapılandırma taslağı; uygulanmadı, bağlantı kurulmadı” uyarısıyla); başka her araç/yüzey ENGELLİ — YETERSİZ KANIT döner; taslağı görmek onun kabulü veya etkinleştirilmesi değildir); **Codex CLI** de seçilebilir bir ajan yüzeyidir (proje dosyası TOML: `.codex/config.toml`, yalnızca Codex'in güvendiği projede okunur) ama **TOML önizlemesi uygulanmadı**: yalnızca `TOML_PREVIEW_NOT_IMPLEMENTED` durumu ve elle yönerge gösterilir, hiçbir metin işlenmez, JSON dosyası üretilmez; her tarihsel katalog aracı için Codex uyumluluğu **bilinmiyor**dur (kanıt satırı yok), bu yüzden “kullanmak istiyorum” seçilemez; Projeler sayfasındaki **“Diğer ajanlar ve MCP/Skills kullanım kılavuzu”** uygulamanın yönetmediği her istemci için tek ortak elle iş akışıdır (model/API sağlayıcısı ≠ ajan istemcisi; kanıt yoksa `MANUAL_VERIFY`, dosya yolu veya biçim uydurulmaz); kabul ettiğiniz her istek için **son kayıtlı envanter gözlemini** (bulundu / bulunamadı / belirlenemedi / eski / taranmadı) isteğinizden ayrı, dayanak tarama ve izinleriyle gösterir | Tercih "istek"tir: kurulu, doğrulanmış veya bir ajanda etkin olduğu anlamına gelmez; yapılandırma önizlemesi hiçbir dosyayı okumaz, yazmaz ve uygulamaz (“UYGULANMADI”), onay vermez, gerçek yazma kapalıdır; hiçbir şey kurmaz, çalıştırmaz, ajan ayarına yazmaz; "Gerçek durum" bilgisayarı denetlemez, uygulamanın kendi kaydıdır; gözlem yalnızca veritabanındaki **kayıtlı** son tarama sonucudur, canlı denetim değildir ve matris hiçbir tarama başlatmaz; ad eşleşmesi kimlik, bulunması kurulum veya işlev doğrulaması değildir |
| **İncelenmesi Gerekenler** (Projeler sayfası ve Ana Sayfa özeti) | Kayıtlı kararlarınızdan, katalog işaretlerinden (önemli değişiklik, kaldırılmış araç), hatırlatma tarihlerinden ve son **kayıtlı** envanter sonucundan türetilen, yalnızca okunur bir liste; her öğe tek bir proje + araç + işletim sistemi + ajan yüzeyi anahtarıdır ve "Matriste incele" ile tam satırı açar; eksik, bekleyen veya başarısız okumada sahte bir "sıfır" göstermez | Hiçbir karar vermez, kaydetmez, taramaz, kurmaz; bir öğeyi görmek sayıyı azaltmaz ("gördüm"/erteleme işareti yok); "bulundu" kurulu, doğrulanmış veya çalışıyor demek değildir |
| Öneriler | Sabit kurallarla çalışan, yapay zekâ çağırmayan öneri önizlemesi | Hiçbir şey kurmaz veya etkinleştirmez |
| **Bilgisayar Envanteri** | İzin verdiğiniz bölümlerde (PATH, Claude Code kullanıcı dosyaları, tek bir proje klasörü) araçların **varlığını** salt okunur olarak gözlemler; isteğe bağlı SHA-256 parmak izi | Program çalıştırmaz, sürüm sormaz, ağa bağlanmaz; "bulundu ≠ yapılandırıldı ≠ çalışıyor" ayrımını korur; hiçbir gerçek aracı "doğrulanmış" saymaz |
| Yedek önizlemesi | Eski veritabanı yedeklerinde kişisel veri izi olup olmadığını (kapsamı ve sınırlarıyla) gösterir | Hiçbir yedeği silmez, taşımaz veya değiştirmez |
| **Kurulum Planı** | Seçtiğiniz araç/platform/ajan için "kurulsaydı neler olurdu" taslağını gösterir: adımlar, ön koşullar (yalnızca GÜNCEL ve izinli tarama kanıtıyla), ağ/telemetri, değişecek yapılandırma, çakışmalar, **tarif ve onay durumu**, geri almanın yok/tasarlanmış/benzetilmiş olduğu, planın neden uygulanamayacağı | **Hiçbir şey kurmaz.** Plan bir taslaktır, bir izin veya onay değildir; "Kur/Onayla" düğmesi yoktur. Gerçek araçlar için incelenmiş tarif yoktur |
| **Checkpoint Merkezi / GitHub CI Kanıtını Denetle (ECE)** | Kullanıcı isteğiyle herkese açık GitHub Actions kanıtlarını `api.github.com` üzerinden anonim, salt-okunur HTTPS ile kontrol eder; tarihsel/eskimiş CI denemelerini ayırt eder | Token veya GitHub yazma yetkisi kullanmaz; makine PASS sonucu insan onayı veya üretim kabulü anlamına gelmez |
| Etkinlik ve denetim | Zincirleme (hash) denetim kaydı, sağlık kontrolleri, tanılama | Gizli değerleri saklamaz |
| Ayarlar | Tema, sistem tepsisi, kullanıcı kontrollü otomatik başlatma | — |

## MCP sunucusu (`atm-mcp/`, prototip)

`atm-mcp/` ayrı, salt okunur bir yerel stdio MCP sunucusudur. Bir MCP istemcisi (ör. Claude Code, Codex) onu alt süreç olarak başlatır.
Yedi araç sunar: katalog arama ve künye, çalışma zamanı bilgisi, iki checkpoint özeti, kurulum önerisi (her zaman `BLOCKED`) ve öneri
durum kaydı. Hiçbir şey kurmaz, kaldırmaz veya onaylamaz; ağa bağlanmaz; yalnızca iki sabit yerel kanıt dosyasını okur. Bu dosyaları aynı
kullanıcıyla çalışan her program yazabilir; bu yüzden sonuçları doğrulanmamış masaüstü raporudur. Durum: yalnızca inceleme dalındaki CI'da
derlenip sınandı; imzasız, yayınlanmamış, gerçek bir istemciyle denenmemiş.

- Ne yapar, sınırları: [`atm-mcp/README.md`](atm-mcp/README.md)
- Derleme, SHA-256 ve istemciye elle kayıt: [`docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md`](docs/mcp60/MCP_PACKAGING_AND_HOST_SETUP.md)
- Durum aracı v1 → v2 değişikliği: [`docs/mcp60/MCP_STATUS_V1_TO_V2_MIGRATION.md`](docs/mcp60/MCP_STATUS_V1_TO_V2_MIGRATION.md)

## Henüz yapamadıkları

- Araç kurma, kaldırma, güncelleme, sürüm sorgulama, geri alma — **hiçbiri yok**.
- Gerçek bir araç için **incelenmiş tarif yok** (yerleşik tarif listesi bilerek boştur) ve kullanıcı onayı için bir arayüz/kalıcı depo yok; bu yüzden her gerçek plan "uygulanamaz" durumundadır. Tarif kayıt defteri, onay sözleşmesi ve işlem motoru yalnızca sentetik sahte araçlarla, yalıtılmış geçici dizinlerde sınanır ve hiçbir komuta/düğmeye bağlı değildir.
- Bağımsız olarak doğrulanmış bir referans özeti (imzalı kaynak) yok; yerleşik yetkili liste **bilerek boştur**. Bu nedenle hiçbir gerçek araç "kimliği doğrulanmış" olamaz.
- Ajan yapılandırma dosyalarını (ör. `settings.json`, `CLAUDE.md`) düzenleme yok.
- Cihazlar arası eşitleme, otomatik güncelleyici, imzalı kurulum paketi yok.
- Aktif sürüm yoklaması ve aktif güvenlik testi (Strix vb.) yok; yalnızca bir [ilke önerisi](docs/ACTIVE-PROBE-POLICY-PROPOSAL.md) var.

## Desteklenen ve doğrulanmamış platformlar

"Hedef" = yazılımın amaçladığı platform; "Test edilen" = bu depoda gerçekten kanıtı olan ortam. İkisi aynı şey değildir.

| Platform | Hedef | Gerçekte test edilen | Test edilmeyen |
| --- | --- | --- | --- |
| Windows x64 | Evet (Windows 10/11 + WebView2) | Geliştirici makinesinde Windows 11 x64: birim testleri, hata ayıklama derlemesi, WebView2 ile elle arayüz denemesi. GitHub Actions `windows-latest`: derleme + tüm testler | **Release (yayın) derlemesinin yerel olarak çalıştırılması** (Windows Akıllı Uygulama Denetimi yerel imzasız derlemeleri engelleyebilir; yalnızca CI'da doğrulanıyor); başka Windows sürümleri; ARM Windows (desteklenmez) |
| macOS Apple Silicon (arm64) | Evet | Yalnızca GitHub Actions `macos-14` (arm64): derleme, testler, başsız `--self-check`, ikilinin `Mach-O arm64` olduğu | **Gerçek bir Mac'te arayüz (GUI) doğrulaması hiç yapılmadı.** CI başarısı, masaüstü deneyiminin doğrulandığı anlamına gelmez |
| macOS Intel, Linux | Hayır | — | — |

Asgari işletim sistemi sürümleri bu projede ayrıca **sınanmamıştır**; Tauri/WebView2 belgelerindeki gereksinimlere bağlıdır. Evrensel uyumluluk iddia edilmez.

## Güvenlik sınırları (özet)

- Üçüncü taraf program çalıştırılmaz; keşfedilen çalıştırılabilir dosyalar açılmaz (yalnızca isteğe bağlı olarak baytları SHA-256 için okunur). Paket yöneticisi, kabuk veya ajan başlatılmaz.
- **Ağ sınırı:** ECE GitHub CI denetimi yalnız kullanıcı isteği üzerine Rust arka ucundan `api.github.com` adresine anonim, salt-okunur HTTPS çağrıları yapar. Fiziksel Windows'taki sınırlı 6 Kasım 2026 pilotunda WebView2 çalışma zamanı kullanıcı etkileşiminden bağımsız başka HTTPS bağlantıları da oluşturmuştur. Bağlantıların amacı/TLS içeriği doğrulanmamış; veri sızıntısı veya güvenlik ihlali kanıtlanmamıştır. [WebView2 ağ gözlemi: #25](https://github.com/ErenTahiroglu/AI-Toolchain-Manager/issues/25) · [P2B kanıt sınırları: #34](https://github.com/ErenTahiroglu/AI-Toolchain-Manager/issues/34).
- Gizli değerler (anahtarlar, parolalar, jetonlar) günlüklere, arayüze, veritabanına veya Git'e yazılmaz; makineye özgü gözlemler yerelde kalır.
- WebView yalnızca tek tek listelenmiş tipli komutları çağırabilir (kabuk, dosya sistemi, HTTP izni yok).
- Dosya okumaları bağlantı (symlink/junction) izlemeyen katmandan geçer; ağ birimleri reddedilir.
- Bilinen sınırlar: [Phase 2C belgesi](docs/PHASE-2C.md) (özet doğrulama, WAL, TOCTOU sınırları) ve [Phase 2D belgesi](docs/PHASE-2D.md).

## Yerel geliştirme

Gerekenler: Rust (1.90+), Node.js (CI'da 24), Python 3.12 (yalnızca sözleşme testleri), Windows'ta WebView2, macOS'ta Xcode komut satırı araçları.

```bash
npm ci                              # ön yüz bağımlılıkları
npm run typecheck && npm test       # tip denetimi + arayüz testleri (vitest)
npm run tauri dev                   # geliştirme modunda uygulama
cd src-tauri
cargo fmt --check && cargo clippy --all-targets -- -D warnings
cargo test                          # Rust birim ve entegrasyon testleri
cd ..
python -m pip install -r requirements-test.txt
python -m unittest discover -s tests -v    # JSON Schema ve sözleşme testleri
```

Başsız kendi kendini denetleme (arayüz açmaz; sözleşme testlerinin girdisini üretir):

```bash
src-tauri/target/debug/ai-toolchain-manager --self-check out.json
ATM_SELFCHECK_JSON=out.json python -m unittest discover -s tests -v
```

`ATM_DATA_DIR` ortam değişkeni, veritabanı ve yedekler için yalıtılmış bir klasör seçer (testler ve CI bunu kullanır). Verilen değer yoksa işletim sisteminin kullanıcı başına uygulama verisi klasörü kullanılır.

## Test ve CI kanıtı

- Her `development` itme işlemi GitHub Actions'ta Windows x64 ve macOS arm64 üzerinde şunları çalıştırır: Rust biçim/lint (`-D warnings`) ve testler, ön yüz tip denetimi/testi/derlemesi, Python sözleşme testleri, derlenen ikilinin başsız `--self-check` çalıştırması. Kesin SHA ve sonuçlar için [Actions sayfasına](https://github.com/ErenTahiroglu/AI-Toolchain-Manager/actions) bakın; yeşil bir CI yalnızca o koşucunun gerçekten yaptığını kanıtlar.
- Phase 3C yerel sonuçları (Windows 11 x64): Rust 530 test, ön yüz 72 test, Python sözleşme 100 test, hata ayıklama derlemesi ve WebView2 üzerinde elle arayüz denemesi. Sayılar aşama raporlarında güncellenir; bu satır bir sürüm vaadi değildir.
- Kanıt sınırı: macOS CI'ı gerçek Mac masaüstü testi değildir; Windows release derlemesinin yerel doğrulaması yoktur.

## Aşama raporları ve belgeler

- Phase 0 (mimari, şemalar, risk kaydı): [docs/PHASE-0-OVERVIEW.md](docs/PHASE-0-OVERVIEW.md) (eski README, olduğu gibi korundu), [docs/PHASE-0-HANDOFF.md](docs/PHASE-0-HANDOFF.md), [docs/TOOL-COMPATIBILITY.md](docs/TOOL-COMPATIBILITY.md), [docs/RED-TEAM.md](docs/RED-TEAM.md), [docs/RESEARCH-SOURCES.md](docs/RESEARCH-SOURCES.md), [reviews/](reviews/)
- [Phase 1A](docs/PHASE-1A.md) — masaüstü temeli, denetim zinciri, sağlık kontrolleri
- [Phase 1B](docs/PHASE-1B.md) — dinamik katalog, proje tercihleri, öneri önizlemesi
- [Phase 2A](docs/PHASE-2A.md), [Phase 2B](docs/PHASE-2B.md) — salt okunur envanter, geçiş ve gizlilik kapısı, kanıt merdiveni
- [Phase 2C](docs/PHASE-2C.md) — güvenli yedek incelemesi, pasif artefakt kimliği, güven sözleşmesi
- [Phase 2D](docs/PHASE-2D.md) — kurulum planı önizlemesi, taşınabilirlik, evrensel Mach-O doğrulaması
- [Phase 3D-0](docs/PHASE-3D0.md) — ilk gerçek pilot (jq 1.8.2) hazırlık kapısı: çevrimdışı doğrulanmış yayıncı attestation kanıtı, Issue #14 kalan pencereler, gerçek onay tasarımı, gerçek cihaz test planı (indirme/kurulum yok)
- [Phase 3D-0 kapanışı](docs/PHASE-3D0-CLOSURE.md) — Red Team bulguları RT-3D0-01/02: sabitlenmiş imza kaynağı (commit `f0dabad…`), açık ağ izin listesi, resmî GitHub CLI doğrulayıcısı yetkili/elle yazılan doğrulayıcı destekleyici, düzeltilmiş indirme talebi ([Türkçe](docs/phase-3d0/REQUEST-A.tr.md)); hâlâ indirme/kurulum yok
- [Phase 3D-1](docs/PHASE-3D1.md) — Windows-önce jq pilotu hazırlığı: lisans/bildirim incelemesi (`LICENSE_CONDITIONAL`), Windows Hello ile gerçek onay tasarımı (salt okunur kullanılabilirlik yoklaması; anahtar oluşturma/imza hiç çalıştırılmadı), taslak ve ENGELLİ jq tarifi, Issue #14 donanım kapısı, sentetik uçtan uca prova ve önerilen (verilmemiş) kullanıcı yetkileri — hâlâ indirme/kurulum/çalıştırma yok
- [Phase 3D-1 kapanışı](docs/PHASE-3D1-CLOSURE.md) — Red Team bulguları RT-3D1-01/02: onay güvenlik düzeyi yerel veritabanı etiketinden asla alınmaz (canlı kimlik bilgisinden yeniden kurulur); onay verme/tüketme/iptal ile denetim kaydı tek atomik işlemde; Windows Hello tehdit modeli ve Seçenek B (devre dışı aday); lisans Q1–Q3 önerisi; aralıklı başarısız olan yaşam döngüsü testinin nedeni (Windows silme-bekliyor girdileri) — gerçek anahtar/kurulum yok
- [Phase 3D-2](docs/PHASE-3D2.md) — Ürün MVP sıfırlaması: Katalog → önizleme → uygulama içi onay → sonuç → kurulu araç ayrıntıları (SENTETİK araçlarla, gerçek pencerede); onay kimlik doğrulaması DEĞİLDİR; sürüm derlemesinde hiçbir şey kurulamaz; jq için kalan 5 engel, bildirim paketi ve Issue #14 sınırlı pilot değerlendirmesi — jq indirilmedi/kurulmadı/çalıştırılmadı, gerçek Windows Hello anahtarı yok
- [Phase 3D-3](docs/PHASE-3D3.md) — jq Windows pilotu kurulum hazırlığı (kurulum YOK): denetim kaydı hatalarının yutulmaması (Issue #22), kaynak kanıtı ve yerel kullanım lisansı için doğrulanan kayıt biçimleri, aday tarif, saklanan dosya sağlayıcısı, kurulum sonrası geri okuma, ayrıntılı engel listesi ve Türkçe yetki teklifi — jq indirilmedi/kurulmadı/çalıştırılmadı
- [Phase 3D-3B](docs/PHASE-3D3B.md) — jq tarifi için bağımsız inceleme paketi ve çevrimdışı kaynak sözleşmesi: tarifte açık `artifact.origin = local_retained_file` (özete bağlı), plan ve önizlemede "yerel dosya, indirme yok", ayrı kanıt sınıfları, bağımsız yeniden üretilebilir hazırlık (staging) — hiçbir şey incelenmiş sayılmadı, kurulum yok
- [Phase 3C kapanışı](docs/PHASE-3C-CLOSURE.md) — Issue #16: macOS'ta atomik "üzerine yazma yok" taşıma (`RENAME_EXCL`), yalnızca bilinen dosyanın değiştirilmesi, kurulu dosya kayması denetimi
- [Phase 3C](docs/PHASE-3C.md) — Issue #14/#15: tutamaç-göreli, bağlantı izlemeyen dosya sistemi katmanı (Windows + macOS), SQLite'ta kayıtlı yönetici kökü, yalnızca test kipinde tek-dosyalı bağdaştırıcı, sahte anahtar/onay arayüzleri, jq inceleme paketi (gerçek kurulum yok)
- [Phase 3B](docs/PHASE-3B.md) — dosya sahipliği (Issue #14), kaynak kanıtı kararı, pilot karşılaştırması (jq / ripgrep / Gitleaks), arşiv şartnamesi, onay ve denetim tasarımı, taşınabilirlik ve elle test listeleri (gerçek kurulum yok)
- [Phase 3A](docs/PHASE-3A.md) — incelenmiş tarif kayıt defteri, ayrı onay sözleşmesi, sentetik işlem motoru (kur/güncelle/kaldır/geri al/kurtarma); [Gitleaks pilot uygunluk değerlendirmesi](docs/GITLEAKS-PILOT-ASSESSMENT.md) (yalnızca araştırma: uygun değil)
- [Aktif yoklama ilke önerisi](docs/ACTIVE-PROBE-POLICY-PROPOSAL.md) (uygulanmadı), [Windows Akıllı Uygulama Denetimi notu](docs/WINDOWS-SMART-APP-CONTROL.md), [dal yönetimi](docs/BRANCH-GOVERNANCE.md), [ADR'ler](docs/adr/)

## Lisans

Bu projenin kendi kaynak kodu ve belgeleri **PolyForm Noncommercial License 1.0.0** altında lisanslanmıştır (SPDX: `PolyForm-Noncommercial-1.0.0`). Tam ve değiştirilmemiş lisans metni ile zorunlu telif bildirimi (`Required Notice`) için bkz. [`LICENSE.md`](LICENSE.md); resmî kaynak: <https://polyformproject.org/licenses/noncommercial/1.0.0>. Kaynağın kökeni ve doğrulama biçimi: [`docs/license-01/LICENSE_NOTES.md`](docs/license-01/LICENSE_NOTES.md).

- Kaynak kod herkese **görünür**; ancak bu bir **kaynak erişilebilir (source-available)** lisanstır. Açık Kaynak Girişimi (OSI) tarafından onaylı bir **açık kaynak lisansı değildir**.
- Lisans yalnızca kendi metninde tanımlı **ticari olmayan** amaçlar için hak verir; **ticari kullanım hakkı vermez**. Neye izin verildiğini ve neye verilmediğini yalnızca `LICENSE.md` belirler; bu README onun özeti ya da hukuki yorumu değildir.
- Bu lisans **yalnızca bu deponun kendi içeriği** içindir. Bağımlılıkların (npm ve Rust paketleri), kullanılan kütüphanelerin ve katalogda adı geçen üçüncü taraf araçların (ör. Exa, Claude Code, Playwright, jq) lisansları **değişmez**; her biri kendi lisansı ve bildirimleri altındadır. Bir aracın katalogda yer alması onun lisansını değiştirmez veya yeniden lisanslamaz. Üçüncü taraf bildirimleri ayrı tutulur (ör. `docs/phase-3d2/notices/`).

## Dallar

Yalnızca iki kalıcı dal vardır: `main` (kararlı; değiştirilmez) ve `development` (tüm çalışma). Aşama dalları açılmaz; ayrıntı için [dal yönetimi](docs/BRANCH-GOVERNANCE.md).
