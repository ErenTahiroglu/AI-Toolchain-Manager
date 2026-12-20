// ATM-GOV-02 P2B - "GitHub CI Kanıtını Denetle (ECE)" inside the real App, against the in-memory backend. jsdom + user-event only: no real window, no real network.
// The native command is replaced by a controllable fake: nothing here can reach GitHub.
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import panelSource from "./components/CiEvidencePanel.tsx?raw";
import apiSource from "./api.ts?raw";
import { TRUST_LABEL } from "./checkpointView";
import { LABEL_AUTHORIZATION, LABEL_HISTORICAL, LABEL_MACHINE, LABEL_REVIEW } from "./ciAssessment";
import { goodReport } from "./test/ciReport";
import { forgetExportForTests } from "./components/CiEvidencePanel";
import { createBackend, type Backend } from "./test/backend";
import type { CiAssessmentReport } from "./types";

const SHA = "dd37b04f730569c3a8ad1b929ee6b80052ef22e2";
const RUN = "41217731446";

let backend: Backend;
type Pending = { args: Record<string, unknown>; resolve: (v: unknown) => void; reject: (e: unknown) => void };
let assessCalls: Pending[];
let assessImpl: ((args: Record<string, unknown>) => Promise<unknown>) | null;
let exportCalls: Pending[];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "export_atm_checkpoint_snapshot") {
      return new Promise((resolve, reject) => exportCalls.push({ args: args ?? {}, resolve, reject }));
    }
    if (cmd === "assess_atm_checkpoint") {
      return new Promise((resolve, reject) => {
        assessCalls.push({ args: args ?? {}, resolve, reject });
        if (assessImpl) assessImpl(args ?? {}).then(resolve, reject);
      });
    }
    return backend.handle(cmd, args);
  },
}));

let fetchSpy: ReturnType<typeof vi.fn>;
beforeEach(() => {
  backend = createBackend();
  assessCalls = [];
  exportCalls = [];
  assessImpl = null;
  forgetExportForTests();
  fetchSpy = vi.fn();
  vi.stubGlobal("fetch", fetchSpy);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const nav = () => screen.getByRole("navigation", { name: "Ana gezinme" });
/** Navigates inside the already rendered App (no second render). */
const toCheckpoints = async () => {
  await userEvent.click(within(nav()).getByRole("button", { name: "Checkpoint Merkezi" }));
  await screen.findByRole("heading", { level: 1, name: "Checkpoint Merkezi" });
};
const goCheckpoints = async () => {
  render(<App />);
  await toCheckpoints();
};
const shaBox = () => screen.getByRole("textbox", { name: /Tam commit SHA/ });
const runBox = () => screen.getByRole("textbox", { name: /çalıştırma kimliği/ });
const attemptBox = () => screen.getByRole("textbox", { name: /Deneme numarası/ });
const submitButton = () => screen.getByRole("button", { name: "GitHub CI Kanıtını Denetle" });
const fill = (sha: string, run: string, attempt = "1") => {
  fireEvent.change(shaBox(), { target: { value: sha } });
  fireEvent.change(runBox(), { target: { value: run } });
  fireEvent.change(attemptBox(), { target: { value: attempt } });
};
const result = () => screen.queryByRole("region", { name: "GitHub CI denetim sonucu" });
const text = (el: Element | null) => el?.textContent?.replace(/\s+/g, " ") ?? "";
/** RT-01: the native answer is `{ assessmentId, report }`. */
const AID = "0123456789abcdef0123456789abcdef";
const AID2 = "fedcba9876543210fedcba9876543210";
const resolveWith = async (i: number, report: unknown, assessmentId = AID) =>
  act(async () => assessCalls[i].resolve({ assessmentId, report }));

describe("no network, no command at mount, navigation or startup", () => {
  it("opening the page makes no assess call and no fetch; the manual viewer and the new section both exist and are separate", async () => {
    await goCheckpoints();
    await waitFor(() => expect(backend.calls.length).toBeGreaterThan(0));
    expect(assessCalls).toHaveLength(0);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(backend.calls.some((c) => c.cmd === "assess_atm_checkpoint")).toBe(false);
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Checkpoint Merkezi");
    expect(screen.getByRole("heading", { level: 2, name: "GitHub CI Kanıtını Denetle (ECE)" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /Checkpoint metaverisi/ })).toBeInTheDocument();
    expect(within(nav()).getAllByRole("button")).toHaveLength(10);
  });

  it("the manual viewer keeps its untrusted meaning: the first note on the page is still the source-claim label, and the new section says it is separate", async () => {
    await goCheckpoints();
    expect(screen.getAllByRole("note")[0]).toHaveTextContent(TRUST_LABEL);
    const section = screen.getByRole("heading", { level: 2, name: "GitHub CI Kanıtını Denetle (ECE)" }).closest("section")!;
    expect(text(section)).toMatch(/yapıştırma alanından ayrıdır/);
    // Typing in the paste box never reaches the native command.
    fireEvent.change(screen.getByRole("textbox", { name: /Checkpoint metaverisi/ }), { target: { value: `{"x":"${SHA}"}` } });
    expect(assessCalls).toHaveLength(0);
    expect(shaBox()).toHaveValue("");
  });

  it("typing in the three fields, tabbing and clearing make no command call", async () => {
    await goCheckpoints();
    fill(SHA, RUN, "2");
    await userEvent.tab();
    fill("", "", "1");
    expect(assessCalls).toHaveLength(0);
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("invalid input is rejected before anything is sent", () => {
  it("every malformed value shows the fixed message and sends nothing", async () => {
    await goCheckpoints();
    const bad: [string, string, string][] = [
      ["", RUN, "1"], ["dd37b04", RUN, "1"], [SHA.toUpperCase(), RUN, "1"], [SHA + "0", RUN, "1"], ["development", RUN, "1"],
      [SHA, "", "1"], [SHA, "0", "1"], [SHA, "-1", "1"], [SHA, "1e3", "1"], [SHA, "9007199254740992", "1"],
      [SHA, RUN, ""], [SHA, RUN, "0"], [SHA, RUN, "1001"], [SHA, RUN, "1.5"],
    ];
    for (const [sha, run, att] of bad) {
      fill(sha, run, att);
      await userEvent.click(submitButton());
      expect(screen.getAllByRole("alert").some((a) => /Hiçbir istek gönderilmedi/.test(a.textContent ?? "")), `${sha}|${run}|${att}`).toBe(true);
    }
    expect(assessCalls).toHaveLength(0);
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("the explicit submit", () => {
  it("sends exactly the three fields once, shows the machine evidence with the four fixed labels, and never an acceptance", async () => {
    await goCheckpoints();
    fill(SHA, RUN, "1");
    await userEvent.click(submitButton());
    expect(assessCalls).toHaveLength(1);
    expect(assessCalls[0].args).toEqual({ request: { commitSha: SHA, runId: 41217731446, runAttempt: 1 } });
    await resolveWith(0, goodReport());
    const region = await screen.findByRole("region", { name: "GitHub CI denetim sonucu" });
    const t = text(region);
    for (const label of [LABEL_MACHINE, LABEL_REVIEW, LABEL_AUTHORIZATION, LABEL_HISTORICAL]) expect(t, label).toContain(label);
    expect(t).toContain("ErenTahiroglu/AI-Toolchain-Manager");
    expect(t).toContain("1413039335");
    expect(t).toContain(SHA);
    expect(t).toContain("41217731446");
    expect(t).toContain("9f4e53e0a944a7681fb49957f0d5e30597c3148a");
    expect(t).toContain("atm-ci-two-runner-v1");
    expect(t).toContain("VERIFIED_PASS");
    expect(t).toContain("ASSESSED_LIMITATIONS");
    expect(t).toMatch(/kabul değildir/);
    // never a general accepted state, no success styling, no link, no image
    expect(t).not.toMatch(/kabul edildi|onaylandı|accepted|approved|checkpoint kabul/i);
    expect(region.querySelector("a, img, svg, progress, meter, [class*='success'], [class*='passed'], [class*='badge'], [class*='green']")).toBeNull();
    // the explanatory text states the real network behaviour and the unresolved WebView issue
    const section = screen.getByRole("heading", { level: 2, name: "GitHub CI Kanıtını Denetle (ECE)" }).closest("section")!;
    expect(text(section)).toMatch(/api\.github\.com/);
    expect(text(section)).toMatch(/Issue #25\) çözülmüş değildir/);
    expect(text(section)).toMatch(/en son denemesini/);
  });

  it("prevents duplicate submissions while one is pending", async () => {
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    expect(submitButton()).toBeDisabled();
    fireEvent.submit(submitButton().closest("form")!); // Enter / a forced submit
    await userEvent.click(submitButton());
    expect(assessCalls).toHaveLength(1);
    await resolveWith(0, goodReport());
    await screen.findByRole("region", { name: "GitHub CI denetim sonucu" });
    expect(submitButton()).toBeEnabled();
  });

  it("an answer that arrives after the inputs were edited is never shown for the new inputs", async () => {
    await goCheckpoints();
    fill(SHA, RUN, "1");
    await userEvent.click(submitButton());
    expect(assessCalls).toHaveLength(1);
    fireEvent.change(runBox(), { target: { value: "41217731447" } }); // edit while pending
    await resolveWith(0, goodReport()); // the OLD answer arrives
    expect(result()).toBeNull();
    expect(document.body.textContent).not.toContain("VERIFIED_PASS");
    expect(runBox()).toHaveValue("41217731447");
    expect(submitButton()).toBeEnabled();
    // a fresh submit for the new inputs works and shows only its own answer
    await userEvent.click(submitButton());
    expect(assessCalls).toHaveLength(2);
    expect(assessCalls[1].args).toEqual({ request: { commitSha: SHA, runId: 41217731447, runAttempt: 1 } });
    await resolveWith(1, goodReport({ provenance: { ...goodReport().provenance, runId: 41217731447 } }));
    expect(text(await screen.findByRole("region", { name: "GitHub CI denetim sonucu" }))).toContain("41217731447");
  });

  it("editing after a result removes the result; a late answer for the old inputs cannot come back", async () => {
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    await resolveWith(0, goodReport());
    await screen.findByRole("region", { name: "GitHub CI denetim sonucu" });
    fireEvent.change(attemptBox(), { target: { value: "2" } });
    expect(result()).toBeNull();
  });
});

describe("what is never shown as success", () => {
  it("an answer with an unknown value, another target or a contradiction is shown only as unrecognized", async () => {
    const bad: Partial<CiAssessmentReport>[] = [
      { review: "INDEPENDENT_REVIEW_PASS" }, { authorization: "EXPLICITLY_AUTHORIZED" }, { freshness: "CURRENT_HEAD" }, { outcome: "ACCEPTED" }, { ci: "FAILED" },
      { provenance: { ...goodReport().provenance, commitSha: "0".repeat(40) } },
    ];
    for (const over of bad) {
      const { unmount } = render(<App />);
      await userEvent.click(within(nav()).getByRole("button", { name: "Checkpoint Merkezi" }));
      await screen.findByRole("heading", { level: 1, name: "Checkpoint Merkezi" });
      fill(SHA, RUN);
      const before = assessCalls.length;
      await userEvent.click(submitButton());
      await resolveWith(before, goodReport(over));
      const region = await screen.findByRole("region", { name: "GitHub CI denetim sonucu" });
      expect(text(region), JSON.stringify(over)).toContain("Sonuç tanınmadı");
      expect(text(region)).not.toContain("VERIFIED_PASS");
      expect(text(region)).not.toContain(LABEL_MACHINE);
      unmount();
    }
  });

  it("a provider failure is shown as 'no evidence obtained', explicitly not a CI failure, and without a verdict about the checkpoint", async () => {
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    await resolveWith(
      0,
      goodReport({ outcome: "INSUFFICIENT_EVIDENCE", ci: "UNVERIFIED_RUN", availability: "UNREACHABLE", review: "NOT_EVALUATED", freshness: "NOT_EVALUATED", error: "PROVIDER_FAILURE", providerFailure: "NETWORK_UNAVAILABLE" }),
    );
    const t = text(await screen.findByRole("region", { name: "GitHub CI denetim sonucu" }));
    expect(t).toMatch(/Bu, bir CI başarısızlığı DEĞİLDİR/);
    expect(t).toMatch(/Ağa ulaşılamadı/);
    expect(t).toContain(LABEL_REVIEW);
    expect(t).toContain(LABEL_AUTHORIZATION);
    expect(t).not.toMatch(/VERIFIED_PASS|ASSESSED_LIMITATIONS|ASSESSED_FAIL/);
  });

  it("a superseded attempt is refused with its own explanation and no CI verdict", async () => {
    await goCheckpoints();
    fill(SHA, RUN, "1");
    await userEvent.click(submitButton());
    await resolveWith(0, goodReport({ outcome: "NOT_ASSESSED", ci: "NOT_EVALUATED", availability: "NOT_EVALUATED", review: "NOT_EVALUATED", freshness: "NOT_EVALUATED", error: "ATTEMPT_NOT_LATEST" }));
    const t = text(await screen.findByRole("region", { name: "GitHub CI denetim sonucu" }));
    expect(t).toMatch(/en son denemesi değil/);
    expect(t).toMatch(/karıştırılmaz/);
    expect(t).not.toContain("VERIFIED_PASS");
  });

  it("a native error (for example 'busy') is shown as a fixed sentence with its code and no CI result", async () => {
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    await act(async () => assessCalls[0].reject({ code: "CI_ASSESS_BUSY", message: "Bir GitHub CI denetimi zaten sürüyor; bitmesini bekleyin." }));
    const alert = await screen.findByRole("alert", { name: "GitHub CI denetim hatası" });
    expect(alert).toHaveTextContent("CI_ASSESS_BUSY");
    expect(alert).toHaveTextContent("Hiçbir CI sonucu üretilmedi");
    expect(result()).toBeNull();
    expect(submitButton()).toBeEnabled();
  });

  it("an unreadable IPC failure is shown as a generic fixed error, never as a CI result", async () => {
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    await act(async () => assessCalls[0].reject(new Error("raw C:\\Users\\someone\\secret path and token ghp_x")));
    const alert = await screen.findByRole("alert", { name: "GitHub CI denetim hatası" });
    expect(alert.textContent).not.toMatch(/Users|ghp_|secret/);
    expect(alert).toHaveTextContent("IPC_FAILED");
  });
});

describe("leaving the page keeps nothing", () => {
  it("a late answer after navigation is dropped, and nothing of the inputs or the result stays in the document or in storage", async () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    await goCheckpoints();
    fill(SHA, RUN);
    await userEvent.click(submitButton());
    await userEvent.click(within(nav()).getByRole("button", { name: "Ana Sayfa" }));
    await act(async () => assessCalls[0].resolve({ assessmentId: AID, report: goodReport() }));
    expect(document.body.textContent).not.toContain(SHA);
    expect(document.body.textContent).not.toContain("VERIFIED_PASS");
    expect(setItem).not.toHaveBeenCalled();
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });
});

describe("source boundary", () => {
  it("the panel has no timer, storage, network, link, clipboard or HTML-injection API, and calls the command only from the submit handler", () => {
    const forbidden = /setTimeout|setInterval|queueMicrotask|localStorage|sessionStorage|indexedDB|fetch\(|XMLHttpRequest|WebSocket|navigator\.|window\.open|dangerouslySet|innerHTML|eval\(|new Function|<a\s|href=/;
    expect(panelSource).not.toMatch(forbidden);
    expect(panelSource.match(/api\.assessAtmCheckpoint\(/g)).toHaveLength(1);
    // the single call sits inside the submit handler, not in an effect or at render
    const submitBody = panelSource.split("const submit = ")[1].split("const invalidField")[0];
    expect(submitBody).toContain("api.assessAtmCheckpoint(");
    for (const effect of panelSource.matchAll(/useEffect\(\(\) => \{[\s\S]*?\n  \}, \[[^\]]*\]\);/g)) expect(effect[0]).not.toContain("api.");
  });

  it("the command is registered in api.ts once, with the request object as its only argument", () => {
    expect(apiSource.match(/"assess_atm_checkpoint"/g)).toHaveLength(1);
    expect(apiSource).toContain('call<AssessedCheckpoint>("assess_atm_checkpoint", { request })');
  });
});

describe("privacy copy", () => {
  it("Settings no longer promises 'no network request' absolutely; it names the one command-scoped exception and keeps Issue #25 unresolved", async () => {
    render(<App />);
    await userEvent.click(within(nav()).getByRole("button", { name: "Ayarlar" }));
    await screen.findByRole("heading", { level: 1, name: "Ayarlar" });
    const privacy = screen.getByRole("heading", { level: 2, name: "Gizlilik" }).closest("section")!;
    const t = text(privacy);
    expect(t).not.toContain("hiçbir ağ isteği yapmaz");
    expect(t).toMatch(/bir tek istisna/);
    expect(t).toMatch(/GitHub CI Kanıtını Denetle/);
    expect(t).toMatch(/api\.github\.com/);
    expect(t).toMatch(/Issue #25\) bu ifadenin dışındadır, çözülmüş değildir/);
    expect(t).toMatch(/Telemetri yok/);
  });
});

describe("S2-C1b: explicit export of the displayed result for the local MCP server", () => {
  const exportButton = () => screen.queryByRole("button", { name: "Bu sonucu MCP için dışa aktar" });
  const exportRegion = () => screen.queryByRole("region", { name: "MCP için dışa aktarma" });
  const outcomeRegion = () => screen.queryByRole("region", { name: "Son dışa aktarma sonucu" });
  const showGood = async () => {
    await goCheckpoints();
    fill(SHA, RUN, "1");
    await userEvent.click(submitButton());
    await resolveWith(0, goodReport());
    await screen.findByRole("region", { name: "GitHub CI denetim sonucu" });
  };
  const okResult = (outcome = "CREATED") => ({ schema: "atm.ci-export.v1", outcome, directoryFlushed: true, recordedAt: "2026-12-08T10:00:00Z", validUntil: "2026-12-08T11:00:00Z", locationMode: "NATIVE" });

  it("there is no export control before a result, while an assessment is pending, or for an unrecognized answer", async () => {
    await goCheckpoints();
    expect(exportButton()).toBeNull();
    fill(SHA, RUN, "1");
    await userEvent.click(submitButton());
    expect(exportButton()).toBeNull();
    await resolveWith(0, goodReport({ ci: "SOMETHING_NEW" }));
    expect(exportButton()).toBeNull();
    expect(exportCalls).toHaveLength(0);
  });

  it("RT-01: an answer without a well-formed assessment id is not recognized and cannot be exported", async () => {
    const answers = [goodReport(), { assessmentId: "ABC", report: goodReport() }, { assessmentId: AID, report: goodReport(), extra: 1 }, { report: goodReport() }];
    render(<App />);
    for (const answer of answers) {
      assessCalls = [];
      await toCheckpoints();
      fill(SHA, RUN, "1");
      await userEvent.click(submitButton());
      await act(async () => assessCalls[0].resolve(answer));
      expect(text(result())).toMatch(/Sonuç tanınmadı/);
      expect(exportButton()).toBeNull();
      await userEvent.click(within(nav()).getByRole("button", { name: "Ana Sayfa" }));
    }
    expect(exportCalls).toHaveLength(0);
  });

  it("the block explains what is written, what it replaces, the one-hour window and that it is unattested, not an acceptance and not an installation authorization", async () => {
    await showGood();
    const t = text(exportRegion());
    expect(t).toMatch(/tek bir dosya/);
    expect(t).toMatch(/önceki ATM kaydının yerini alır/);
    expect(t).toMatch(/tam olarak bu denetim/);
    expect(t).toMatch(/bir saat/);
    expect(t).toMatch(/doğrulanmamış|imzasız/);
    expect(t).toMatch(/aynı kullanıcı/);
    expect(t).toMatch(/insan kabulü değildir/);
    expect(t).toMatch(/kurulum izni değildir/);
    expect(exportCalls).toHaveLength(0); // nothing is exported automatically
  });

  it("RT-01: one click sends the displayed assessment id with its commit, run and attempt and nothing else; a second click while pending sends nothing", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await userEvent.click(exportButton()!);
    expect(exportCalls).toHaveLength(1);
    expect(exportCalls[0].args).toEqual({ request: { assessmentId: AID, commitSha: SHA, runId: 41217731446, runAttempt: 1 } });
    expect(exportButton()).toBeDisabled();
    expect(text(outcomeRegion())).toMatch(/Dışa aktarılıyor/);
    await act(async () => exportCalls[0].resolve(okResult()));
    const t = text(outcomeRegion());
    expect(t).toMatch(/Kayıt oluşturuldu/);
    expect(t).toContain(SHA);
    expect(t).toContain("2026-12-08T10:00:00Z");
    expect(t).toContain("2026-12-08T11:00:00Z");
    expect(t).not.toMatch(/kabul edildi|onaylandı|accepted|approved/i);
  });

  it("RT-01: after a newer assessment of the same checkpoint, the export names the NEWER result's own id", async () => {
    await showGood();
    await userEvent.click(submitButton());
    await resolveWith(1, goodReport(), AID2);
    await userEvent.click(exportButton()!);
    expect(exportCalls[0].args).toEqual({ request: { assessmentId: AID2, commitSha: SHA, runId: 41217731446, runAttempt: 1 } });
  });

  it("REPLACED_OLD_KEPT says that the old record stays in the evidence folder; an unflushed folder entry is mentioned", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve({ ...okResult("REPLACED_OLD_KEPT"), directoryFlushed: false }));
    const t = text(outcomeRegion());
    expect(t).toMatch(/Eski kayıt.*geçici bir adla/);
    expect(t).toMatch(/klasör kaydı diske zorlanamadı/);
  });

  it("REPLACED_OLD_UNCONFIRMED says that the old record could not be confirmed and is never described as kept", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve(okResult("REPLACED_OLD_UNCONFIRMED")));
    const t = text(outcomeRegion());
    expect(t).toMatch(/Eski kaydın durumu doğrulanamadı/);
    expect(t).toMatch(/kalmış olabilir/);
    expect(t).not.toMatch(/Eski kayıt silinemedi ve kanıt klasöründe geçici bir adla duruyor/);
  });

  it("UNCHANGED says that the same record was already there and that nothing was written", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve(okResult("UNCHANGED")));
    const t = text(outcomeRegion());
    expect(t).toMatch(/Aynı kayıt .* zaten vardı; hiçbir dosya yazılmadı/);
    expect(t).not.toMatch(/Kayıt oluşturuldu|Kayıt değiştirildi/);
  });

  it("a native refusal or an uncertain state is shown with its code and message, never as a success", async () => {
    for (const [i, code] of ["CI_EXPORT_EXPIRED", "CI_EXPORT_STATE_UNCERTAIN", "CI_EXPORT_PREVIOUS_DISPLACED", "CI_EXPORT_SUPERSEDED"].entries()) {
      if (i === 0) await showGood();
      await userEvent.click(exportButton()!);
      await act(async () => exportCalls[i].reject({ code, message: "Sabit Türkçe açıklama." }));
      const t = text(outcomeRegion());
      expect(t).toContain(code);
      expect(t).toMatch(/Dışa aktarılamadı ya da sonucu kesin değil/);
      expect(t).not.toMatch(/Kayıt oluşturuldu|Kayıt değiştirildi/);
    }
  });

  it("CR-08: a NATIVE export says the local MCP server can see it", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve(okResult()));
    const t = text(outcomeRegion());
    expect(t).toMatch(/yerel MCP sunucusunun okuduğu klasör/);
    expect(t).not.toMatch(/GÖRMEZ/);
  });

  it("CR-08: an isolated export says clearly that the local MCP server CANNOT see it", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve({ ...okResult(), locationMode: "ISOLATED_NOT_VISIBLE_TO_MCP" }));
    const t = text(outcomeRegion());
    expect(t).toMatch(/yalıtılmış/);
    expect(t).toMatch(/yerel MCP sunucusu bu kaydı GÖRMEZ/);
    expect(t).not.toMatch(/yerel MCP sunucusunun okuduğu klasör/);
  });

  it("CR-08: a missing or unknown location mode is not shown as a success", async () => {
    await showGood();
    for (const [i, mode] of [undefined, "SOMEWHERE", 7].entries()) {
      await userEvent.click(exportButton()!);
      await act(async () => exportCalls[i].resolve({ ...okResult(), locationMode: mode }));
      expect(text(outcomeRegion())).toMatch(/tanınmadı/);
      expect(text(outcomeRegion())).not.toMatch(/Kayıt oluşturuldu/);
    }
  });

  it("an unknown success shape is not shown as a success", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await act(async () => exportCalls[0].resolve({ schema: "other", outcome: "CREATED" }));
    expect(text(outcomeRegion())).toMatch(/tanınmadı/);
  });

  it("RT-01/2.2: editing the inputs during an export removes the result and the button, but the export outcome is still shown, labeled with its own checkpoint", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    fill(SHA, "41217731447", "1");
    expect(exportRegion()).toBeNull();
    expect(result()).toBeNull();
    await act(async () => exportCalls[0].resolve(okResult()));
    const t = text(outcomeRegion());
    expect(t).toMatch(/Kayıt oluşturuldu/);
    expect(t).toContain("41217731446");
    expect(t).toMatch(/şu anda gösterilen denetime değil/);
  });

  it("RT-01/2.2: a failure that arrives after an edit is shown too (never discarded)", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    fill(SHA, "41217731447", "1");
    await act(async () => exportCalls[0].reject({ code: "CI_EXPORT_STATE_UNCERTAIN", message: "Son durum bilinmiyor." }));
    expect(text(outcomeRegion())).toContain("CI_EXPORT_STATE_UNCERTAIN");
  });

  it("RT-01/2.2: leaving the page during an export does not lose the outcome; it is shown when the page is opened again", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await userEvent.click(within(nav()).getByRole("button", { name: "Ana Sayfa" }));
    await act(async () => exportCalls[0].resolve(okResult("REPLACED")));
    await toCheckpoints();
    const t = text(outcomeRegion());
    expect(t).toMatch(/Kayıt değiştirildi/);
    expect(t).toContain(SHA);
    // the assessment result itself is not kept
    expect(result()).toBeNull();
  });

  it("RT-01/2.2: a pending export seen after returning to the page is updated when it finishes", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    await userEvent.click(within(nav()).getByRole("button", { name: "Ana Sayfa" }));
    await toCheckpoints();
    expect(text(outcomeRegion())).toMatch(/Dışa aktarılıyor/);
    expect(submitButton()).toBeDisabled();
    await act(async () => exportCalls[0].resolve(okResult()));
    expect(text(outcomeRegion())).toMatch(/Kayıt oluşturuldu/);
    expect(submitButton()).toBeEnabled();
  });

  it("a new assessment cannot be submitted while an export is pending", async () => {
    await showGood();
    await userEvent.click(exportButton()!);
    expect(submitButton()).toBeDisabled();
    await act(async () => exportCalls[0].resolve(okResult()));
    expect(submitButton()).not.toBeDisabled();
  });

  it("source: the export command is called once, only from its click handler, with the request object only", () => {
    expect(panelSource.match(/api\.exportAtmCheckpointSnapshot\(/g)).toHaveLength(1);
    const handler = panelSource.split("const doExport = ")[1].split("\n  };")[0];
    expect(handler).toContain("api.exportAtmCheckpointSnapshot(");
    expect(handler).toContain("assessmentId: view.assessmentId");
    expect(apiSource.match(/"export_atm_checkpoint_snapshot"/g)).toHaveLength(1);
    expect(apiSource).toContain('call<ExportCheckpointResult>("export_atm_checkpoint_snapshot", { request })');
    expect(panelSource).not.toContain("Yazma yapılmaz; hiçbir şey kaydedilmez.");
  });
});
