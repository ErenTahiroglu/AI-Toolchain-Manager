// ATM-GOV-02 P2B - "GitHub CI Kanıtını Denetle (ECE)": ONE explicit, user-initiated, read-only look at the public CI evidence of ONE run of THIS
// repository, judged by the independent ECE verifier in Rust. It is rendered on the Checkpoint Merkezi page but is SEPARATE from the manual
// viewer above it: that viewer parses text the user pasted and keeps it as an UNTRUSTED claim; nothing pasted there is ever sent here.
//
// The only call to the native side happens inside the form's submit handler: never on mount, in an effect, on a timer, on navigation or at
// startup. The result lives in this component's state only (no browser storage, no cache). If the inputs are edited while a request is pending,
// that request's answer is discarded: an old answer is never shown for new inputs. The result is a machine CI observation: it is not an acceptance,
// not a review and not an authorization, and it is never styled as a success.
//
// MCP #60 S2-C1b: under a recognized result, a SEPARATE button exports exactly that result (Rust keeps the last completed assessment in memory)
// as one unattested snapshot file for the local MCP server. Only the click handler calls it. While an export is pending, no new assessment can
// be submitted.
// RT-01: the native answer carries an opaque `assessmentId`; the export sends that id with the displayed commit, run and attempt, so Rust can
// refuse a newer result of the same checkpoint. RT-01/2.2: an export that was started is never hidden. Its outcome (success, uncertainty or
// failure) is kept in this module's memory (not in browser storage) with the commit, run and attempt it belongs to, and stays visible after
// edits, after a new assessment and after the page is left and opened again. A WebView reload loses it; the file itself is not changed by that.
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { api, toAppError } from "../api";
import {
  AUTHORIZATION_LABEL, AVAILABILITY_LABEL, BLOCKING_LABEL, CI_LABEL, describeReport, ERROR_LABEL, FRESHNESS_LABEL, INPUT_ERROR, LABEL_MACHINE, LIMITATION_LABEL,
  makeEceObservation, MAX_RUN_ATTEMPT, OUTCOME_LABEL, parseInput, PROVIDER_FAILURE_LABEL, REQUIRED_JOBS, REVIEW_LABEL, TARGET_REPOSITORY, TARGET_REPOSITORY_ID, TARGET_WORKFLOW,
  type AssessmentView, type InputField, type ObservationEvent,
} from "../ciAssessment";
import type { AppError, AssessAtmCheckpointRequest, ExportCheckpointResult } from "../types";

type View =
  | { kind: "idle" }
  | { kind: "invalid"; field: InputField }
  | { kind: "shown"; asked: AssessAtmCheckpointRequest; assessmentId: string | null; view: AssessmentView }
  | { kind: "error"; error: AppError };

type ExportView =
  | { kind: "pending" }
  | { kind: "done"; result: ExportCheckpointResult }
  | { kind: "unrecognized" }
  | { kind: "error"; error: AppError };

const EXPORT_OUTCOME_LABEL: Record<string, string> = {
  CREATED: "Kayıt oluşturuldu.",
  REPLACED: "Kayıt değiştirildi; önceki ATM kaydının yerini aldı.",
  REPLACED_OLD_KEPT: "Kayıt değiştirildi. Eski kayıt silinemedi ve kanıt klasöründe geçici bir adla duruyor; ATM onu silmez.",
  REPLACED_OLD_UNCONFIRMED: "Kayıt değiştirildi ve yeni dosya doğrulandı. Eski kaydın durumu doğrulanamadı: kanıt klasöründe geçici bir adla kalmış olabilir. ATM onu silmez; klasörü elle kontrol edin.",
  UNCHANGED: "Aynı kayıt kanıt klasöründe zaten vardı; hiçbir dosya yazılmadı, değiştirilmedi ya da eklenmedi.",
};
const UTC_TEXT = /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$/;
const ASSESSMENT_ID = /^[0-9a-f]{32}$/;

/** RT-01: the closed answer `{ assessmentId, report }`; anything else gives no id and no report (shown as "not recognized"). */
function unwrapAssessed(answer: unknown): { assessmentId: string | null; report: unknown } {
  if (answer && typeof answer === "object" && !Array.isArray(answer)) {
    const a = answer as Record<string, unknown>;
    if (Object.keys(a).length === 2 && typeof a.assessmentId === "string" && ASSESSMENT_ID.test(a.assessmentId) && "report" in a) {
      return { assessmentId: a.assessmentId, report: a.report };
    }
  }
  return { assessmentId: null, report: undefined };
}

/** One started export: what it was for, and what happened. */
type ExportRecord = { target: AssessAtmCheckpointRequest; state: ExportView };

/** Module memory (never browser storage): survives edits, new assessments and leaving the page; a WebView reload clears it. */
const exportMemory: { last: ExportRecord | null; listeners: Set<(r: ExportRecord | null) => void> } = { last: null, listeners: new Set() };
function rememberExport(r: ExportRecord) {
  exportMemory.last = r;
  for (const l of exportMemory.listeners) l(r);
}
/** Test seam: the module memory is per test file otherwise. */
export function forgetExportForTests() {
  exportMemory.last = null;
}
const sameTarget = (a: AssessAtmCheckpointRequest, b: AssessAtmCheckpointRequest) =>
  a.commitSha === b.commitSha && a.runId === b.runId && a.runAttempt === b.runAttempt;

/** Only the documented closed shape is shown as a written record; anything else is "not recognized". */
function recognizedExport(r: unknown): r is ExportCheckpointResult {
  if (!r || typeof r !== "object") return false;
  const x = r as Record<string, unknown>;
  return x.schema === "atm.ci-export.v1" && typeof x.outcome === "string" && x.outcome in EXPORT_OUTCOME_LABEL && typeof x.directoryFlushed === "boolean"
    && typeof x.recordedAt === "string" && UTC_TEXT.test(x.recordedAt) && typeof x.validUntil === "string" && UTC_TEXT.test(x.validUntil)
    && (x.locationMode === "NATIVE" || x.locationMode === "ISOLATED_NOT_VISIBLE_TO_MCP");
}

function ExportBlock({ busy, onExport }: { busy: boolean; onExport: () => void }) {
  return (
    <section aria-label="MCP için dışa aktarma" className="panel">
      <h3>Yerel MCP sunucusu için dışa aktar (isteğe bağlı)</h3>
      <ul className="small">
        <li>Yukarıda gösterilen sonucu, denetimin bittiği zamanla birlikte, uygulamanın yerel veri klasöründe <strong>tek bir dosya</strong> olarak yazar. Bu dosya varsa önceki ATM kaydının yerini alır; başka hiçbir dosyaya dokunulmaz.</li>
        <li>Yalnızca <strong>tam olarak bu denetim</strong> dışa aktarılır. Aynı commit için daha sonra başka bir denetim tamamlandıysa dışa aktarma reddedilir; yeniden denetleyin.</li>
        <li>Kayıt, denetimin bittiği andan itibaren <strong>bir saat</strong> geçerlidir; sonra yerel MCP sunucusu onu eskimiş sayar. Dışa aktarma zamanı bu süreyi uzatmaz.</li>
        <li>Kayıt imzasız ve doğrulanmamıştır: aynı kullanıcı hesabında çalışan herhangi bir program aynı dosyayı yazabilir. Bu yüzden MCP sunucusu onu yalnızca “masaüstünün bildirdiği, doğrulanmamış” bir makine gözlemi olarak gösterir.</li>
        <li>Bu kayıt bir insan kabulü değildir, bağımsız inceleme değildir ve bir kurulum izni değildir. Sonraki bir denetim bu kaydı kendiliğinden geri çekmez.</li>
      </ul>
      <p className="actions">
        <button type="button" className="secondary" disabled={busy} onClick={onExport}>Bu sonucu MCP için dışa aktar</button>
      </p>
    </section>
  );
}

/** RT-01/2.2: the outcome of the last started export, with the checkpoint it belongs to. It is never hidden by edits or navigation. */
function ExportOutcome({ record, forShown }: { record: ExportRecord; forShown: boolean }) {
  const { target, state } = record;
  return (
    <section aria-label="Son dışa aktarma sonucu" className="panel">
      <h3>Son dışa aktarma</h3>
      <p className="small">
        Dışa aktarılan denetim: commit <code>{target.commitSha}</code> · çalıştırma {target.runId} · deneme {target.runAttempt}.
        {!forShown && <> Bu sonuç, şu anda gösterilen denetime değil, daha önce dışa aktarılan denetime aittir.</>}
      </p>
      <div aria-live="polite">
        {state.kind === "pending" && <p className="muted small">Dışa aktarılıyor… Sonuç burada gösterilecek; sayfadan ayrılsanız da kaybolmaz.</p>}
        {state.kind === "done" && (
          <p className="banner banner-note small" role="status">
            {EXPORT_OUTCOME_LABEL[state.result.outcome]} Denetim zamanı (UTC): <code>{state.result.recordedAt}</code> · geçerlilik sonu (UTC): <code>{state.result.validUntil}</code>.
            {state.result.locationMode === "NATIVE"
              ? <> Kayıt, yerel MCP sunucusunun okuduğu klasöre yazıldı.</>
              : <> <strong>Kayıt yalıtılmış bir klasöre yazıldı (ATM_DATA_DIR); yerel MCP sunucusu bu kaydı GÖRMEZ.</strong></>}
            {!state.result.directoryFlushed && <> İşletim sistemi klasör kaydı diske zorlanamadı; ani bir kapanmada kayıt kaybolabilir.</>}
            {" "}Bu bir kabul ya da izin değildir.
          </p>
        )}
        {state.kind === "unrecognized" && <p className="banner banner-error small" role="alert">Dışa aktarma yanıtı tanınmadı; hiçbir şey başarılı sayılmadı.</p>}
        {state.kind === "error" && (
          <p className="banner banner-error small" role="alert"><strong>Dışa aktarılamadı ya da sonucu kesin değil.</strong> {state.error.message} <code>{state.error.code}</code></p>
        )}
      </div>
    </section>
  );
}

function Result({ view }: { view: AssessmentView }) {
  if (!view.recognized) {
    return (
      <div className="banner banner-error" role="alert">
        <strong>Sonuç tanınmadı.</strong> Yerel çekirdekten gelen yanıt bu sayfanın bildiği kapalı değerlerle ya da sorulan hedefle uyuşmadı; hiçbir şey geçerli sayılmadı ve gösterilmedi.
      </div>
    );
  }
  const p = view.provenance;
  return (
    <>
      <p className="banner banner-note small" role="note">
        <strong>{LABEL_MACHINE}</strong>{" "}
        <span>Bu, geçmiş bir GitHub Actions çalıştırmasının makine gözlemidir. Bir checkpoint’in kabulü değildir; inceleme ya da insan onayı yerine geçmez.</span>
      </p>
      <dl className="facts">
        <dt>Hedef depo (sabit)</dt><dd>{p.repository} <span className="muted small">(ATM kodunda sabit; bu ad sizin girdiğiniz bir değer değildir)</span></dd>
        <dt>Sayısal depo kimliği (sabit)</dt><dd>{TARGET_REPOSITORY_ID}</dd>
        <dt>İş akışı (sabit)</dt><dd><code>{p.workflowPath}</code></dd>
        <dt>Tam commit</dt><dd><code>{p.commitSha}</code></dd>
        <dt>Çalıştırma kimliği · deneme</dt><dd>{p.runId} · {p.runAttempt}</dd>
        <dt>ECE değişmez revizyonu</dt><dd><code>{p.eceRevision}</code></dd>
        <dt>İlke</dt><dd>{p.policyId} · SHA-256 <code>{p.policyFileSha256}</code></dd>
      </dl>
      <h3>Değerlendirme</h3>
      <dl className="facts">
        <dt>Makine CI sonucu</dt><dd>{CI_LABEL[view.ci]} <code>{view.ci}</code></dd>
        <dt>ECE genel sonucu</dt><dd>{OUTCOME_LABEL[view.outcome]} <code>{view.outcome}</code></dd>
        <dt>Çıktı (artifact)</dt><dd>{AVAILABILITY_LABEL[view.availability]}</dd>
        <dt>İnceleme</dt><dd><strong>{REVIEW_LABEL[view.review]}</strong></dd>
        <dt>Onay</dt><dd><strong>{AUTHORIZATION_LABEL[view.authorization]}</strong></dd>
        <dt>Güncellik</dt><dd><strong>{FRESHNESS_LABEL[view.freshness]}</strong></dd>
      </dl>
      {view.error !== null && (
        <div className="banner banner-error" role="alert">
          <strong>{ERROR_LABEL[view.error]}.</strong>
          {view.providerFailure !== null && <> {PROVIDER_FAILURE_LABEL[view.providerFailure]}.</>}
          <span className="muted"> Bir ağ ya da sağlayıcı sorunu, gözlenmiş bir CI başarısızlığı değildir; bu denetimde CI sonucu hakkında bir şey söylenmedi.</span>
        </div>
      )}
      {view.blocking.length > 0 && (
        <section aria-label="Engelleyici nedenler">
          <h3>Engelleyici nedenler</h3>
          <ul>{view.blocking.map((b) => <li key={b}>{BLOCKING_LABEL[b]}</li>)}</ul>
        </section>
      )}
      <section aria-label="Sınırlar">
        <h3>Sınırlar</h3>
        <ul>{view.limitations.map((l) => <li key={l}>{LIMITATION_LABEL[l]}</li>)}</ul>
      </section>
    </>
  );
}

/** `onObservation` (optional) tells a parent about this panel's own submissions only: started, a recognized result, cleared. Nothing else can produce an observation. */
export function CiEvidencePanel({ onObservation }: { onObservation?: (event: ObservationEvent) => void } = {}) {
  const uid = useId();
  const [sha, setSha] = useState("");
  const [runId, setRunId] = useState("");
  const [attempt, setAttempt] = useState("1");
  const [view, setView] = useState<View>({ kind: "idle" });
  const [pending, setPending] = useState(false);
  const [exportRecord, setExportRecord] = useState<ExportRecord | null>(exportMemory.last);
  const seq = useRef(0); // bumped by every edit and every submit: only the latest submit's answer may be shown
  const mounted = useRef(true);
  const resultRef = useRef<HTMLElement>(null);
  const notify = useRef(onObservation);
  notify.current = onObservation;

  useEffect(() => {
    mounted.current = true;
    exportMemory.listeners.add(setExportRecord);
    setExportRecord(exportMemory.last); // an export that finished while the page was closed
    return () => {
      mounted.current = false; // leaving the page: the inputs and the assessment result are not kept (an export outcome is, see above)
      exportMemory.listeners.delete(setExportRecord);
      notify.current?.({ kind: "cleared" });
    };
  }, []);
  const exportPending = exportRecord?.state.kind === "pending";
  useEffect(() => {
    if (view.kind === "shown" || view.kind === "error") resultRef.current?.focus();
  }, [view]);

  const edited = (set: (v: string) => void) => (value: string) => {
    set(value);
    seq.current += 1; // an answer that is still on its way belongs to the old inputs
    setView({ kind: "idle" }); // the screen never shows a result for inputs that are no longer in the boxes
    notify.current?.({ kind: "cleared" }); // a started export keeps its own, labeled outcome below
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (pending || exportPending) return;
    const parsed = parseInput(sha.trim(), runId.trim(), attempt.trim());
    if (!parsed.ok) {
      setView({ kind: "invalid", field: parsed.field }); // nothing is sent
      notify.current?.({ kind: "cleared" }); // the earlier result is no longer on screen
      return;
    }
    const mine = ++seq.current;
    const asked = parsed.request;
    setPending(true);
    setView({ kind: "idle" });
    notify.current?.({ kind: "started" });
    api.assessAtmCheckpoint(asked).then(
      (answer) => {
        if (!mounted.current) return;
        setPending(false);
        if (mine !== seq.current) return; // the inputs changed meanwhile: this answer is not for them
        const { assessmentId, report } = unwrapAssessed(answer);
        setView({ kind: "shown", asked, assessmentId, view: describeReport(report, asked) });
        const obs = makeEceObservation(report, asked); // the only producer; null for an unrecognized answer
        notify.current?.(obs ? { kind: "result", obs } : { kind: "cleared" });
      },
      (e: unknown) => {
        if (!mounted.current) return;
        setPending(false);
        if (mine !== seq.current) return;
        setView({ kind: "error", error: toAppError(e) });
        notify.current?.({ kind: "cleared" });
      },
    );
  };

  const doExport = () => {
    if (pending || exportPending || view.kind !== "shown" || !view.view.recognized || view.assessmentId === null) return;
    const target = view.asked;
    rememberExport({ target, state: { kind: "pending" } });
    // The outcome is ALWAYS recorded, whatever happened on the page meanwhile (RT-01/2.2): a write is never hidden.
    api.exportAtmCheckpointSnapshot({ ...target, assessmentId: view.assessmentId }).then(
      (r) => rememberExport({ target, state: recognizedExport(r) ? { kind: "done", result: r } : { kind: "unrecognized" } }),
      (e: unknown) => rememberExport({ target, state: { kind: "error", error: toAppError(e) } }),
    );
  };

  const invalidField = view.kind === "invalid" ? view.field : null;
  return (
    <section className="panel" aria-labelledby={`${uid}-h`}>
      <h2 id={`${uid}-h`}>GitHub CI Kanıtını Denetle (ECE)</h2>
      <div className="banner banner-note small" role="note">
        <strong>Yukarıdaki yapıştırma alanından ayrıdır.</strong> Orada yazılanlar kaynak beyanı olarak kalır ve buraya hiçbir şey aktarılmaz. Bu bölüm yalnızca sizin girdiğiniz commit,
        çalıştırma kimliği ve denemeyi, <strong>{TARGET_REPOSITORY}</strong> deposu (sayısal kimlik {TARGET_REPOSITORY_ID}), <code>{TARGET_WORKFLOW}</code> iş akışı ve zorunlu işler{" "}
        <code>{REQUIRED_JOBS[0]}</code> ile <code>{REQUIRED_JOBS[1]}</code> için, ECE doğrulayıcısına denetletir.
      </div>
      <ul className="small">
        <li>
          Düğmeye bastığınızda uygulamanın yerel (Rust) tarafı, <code>api.github.com</code> adresine <strong>tek seferlik, salt okunur, kimliksiz</strong> istekler gönderir.
          Doğrulama genellikle dört istek gerektirir (depo, commit, çalıştırma ve tek sayfalık iş listesi); iş listesi birden çok sayfaya yayılırsa ya da aynı adres içinde
          yönlendirme olursa daha fazla istek gönderilebilir. Bu uygulama kesin bir üst sınır uygulamaz. Denetim diske hiçbir şey yazmaz; son sonuç yalnızca bellekte
          tutulur. Sonucun ayrı bir dosyaya yazılması yalnızca aşağıdaki ayrı dışa aktarma düğmesine basarsanız olur.
        </li>
        <li>
          Bu çağrı yolu, ortamdaki GitHub belirteçlerini okumayan kimliksiz istemci oluşturucusunu kullanır ve bilerek bir GitHub <code>Authorization</code> başlığı eklemez.
          İşletim sistemi ya da ortam ara sunucu ayarları uygulanabilir; ara sunucu kimlik doğrulaması yapılandırılmışsa bunu HTTP altyapısı yönetir ve bu uygulama bunun olamayacağını iddia etmez.
        </li>
        <li>
          GitHub; IP adresinizi ve istemcinin sabit <code>User-Agent</code> değerini (<code>Evidence-Checkpoint-Engine-GOV-02</code>) görür. Kimliksiz erişim, saatte yaklaşık 60 istekle sınırlıdır.
          Bu yerel isteklerin dışında, gömülü WebView2 çalışma zamanının ayrı ağ trafiği (Issue #25) çözülmüş değildir ve bu ifadenin dışındadır.
        </li>
        <li>
          Bu sürüm yalnızca çalıştırmanın <strong>en son denemesini</strong> değerlendirir. Yeniden çalıştırılmış, yani yerini yeni bir denemeye bırakmış eski bir deneme reddedilir;
          iki denemenin verileri hiçbir zaman karıştırılmaz.
        </li>
        <li>Bir geçmiş çalıştırmanın sonucu, dalın şimdiki ucunu (HEAD) onaylamaz. Bir makine sonucu hiçbir zaman checkpoint kabulü, bağımsız inceleme ya da insan onayı sayılmaz.</li>
      </ul>
      <form onSubmit={submit} noValidate>
        <div className="field">
          <label htmlFor={`${uid}-sha`}>Tam commit SHA (40 küçük harfli onaltılık karakter)</label>
          <input id={`${uid}-sha`} type="text" autoComplete="off" spellCheck={false} value={sha} aria-invalid={invalidField === "commitSha"}
            aria-describedby={`${uid}-err`} onChange={(e) => edited(setSha)(e.target.value)} />
        </div>
        <div className="field">
          <label htmlFor={`${uid}-run`}>GitHub Actions çalıştırma kimliği</label>
          <input id={`${uid}-run`} type="text" inputMode="numeric" autoComplete="off" spellCheck={false} value={runId} aria-invalid={invalidField === "runId"}
            aria-describedby={`${uid}-err`} onChange={(e) => edited(setRunId)(e.target.value)} />
        </div>
        <div className="field">
          <label htmlFor={`${uid}-att`}>Deneme numarası (1–{MAX_RUN_ATTEMPT})</label>
          <input id={`${uid}-att`} type="text" inputMode="numeric" autoComplete="off" spellCheck={false} value={attempt} aria-invalid={invalidField === "runAttempt"}
            aria-describedby={`${uid}-err`} onChange={(e) => edited(setAttempt)(e.target.value)} />
        </div>
        <p className="actions">
          <button type="submit" disabled={pending || exportPending}>GitHub CI Kanıtını Denetle</button>
        </p>
      </form>
      <div id={`${uid}-err`} aria-live="polite">
        {pending && <p className="muted small">Denetim sürüyor; GitHub’dan yanıt bekleniyor. Girdiyi değiştirirseniz bu yanıt gösterilmez.</p>}
        {invalidField !== null && <p className="banner banner-error small" role="alert">{INPUT_ERROR[invalidField]} Hiçbir istek gönderilmedi.</p>}
      </div>
      {view.kind === "error" && (
        <section ref={resultRef} tabIndex={-1} aria-label="GitHub CI denetim hatası" className="banner banner-error" role="alert">
          <strong>Denetim yapılamadı.</strong> {view.error.message} <code>{view.error.code}</code>
          <span className="muted"> Hiçbir CI sonucu üretilmedi.</span>
        </section>
      )}
      {view.kind === "shown" && (
        <section ref={resultRef} tabIndex={-1} aria-label="GitHub CI denetim sonucu" className="cp-result">
          <Result view={view.view} />
          {view.view.recognized && view.assessmentId !== null && <ExportBlock busy={pending || exportPending} onExport={doExport} />}
        </section>
      )}
      {exportRecord !== null && (
        <ExportOutcome record={exportRecord} forShown={view.kind === "shown" && sameTarget(view.asked, exportRecord.target)} />
      )}
    </section>
  );
}
