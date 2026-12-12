// Tracemark desktop UI. Every string from the project is inserted with
// textContent, never as HTML.
"use strict";

const { invoke } = window.__TAURI__.core;
const { open } = window.__TAURI__.dialog;
const $ = (id) => document.getElementById(id);

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key === "class") node.className = value;
    else if (key === "text") node.textContent = value;
    else if (key === "onclick") node.addEventListener("click", value);
    else node.setAttribute(key, value);
  }
  node.append(...children.filter((c) => c !== null && c !== undefined && c !== ""));
  return node;
}

let busyCount = 0;
function status(message, kind = "info") {
  const line = $("status");
  line.className = `status ${kind}`;
  line.replaceChildren(kind === "busy" ? el("span", { class: "spinner", "aria-hidden": "true" }) : "", message);
}

async function busy(message, work) {
  busyCount += 1;
  document.body.classList.add("busy");
  status(message, "busy");
  try {
    return await work();
  } catch (error) {
    status(String(error), "error");
    return undefined;
  } finally {
    busyCount -= 1;
    if (!busyCount) document.body.classList.remove("busy");
  }
}

const EVIDENCE = { Syntax: "syntax", StaticAnalysis: "static analysis", Inferred: "inferred" };
const evidenceTag = (e) => el("span", { class: `ev ev-${e}`, title: "Evidence class", text: EVIDENCE[e] || e });

const KIND = {
  Function: ["fn", "k-fn"], Method: ["method", "k-fn"], Class: ["class", "k-type"],
  Struct: ["struct", "k-type"], Interface: ["interface", "k-iface"], Trait: ["trait", "k-iface"],
  Module: ["module", "k-mod"], Enum: ["enum", "k-type"], TypeAlias: ["type", "k-iface"],
};
const kindTag = (kind) => {
  const [label, cls] = KIND[kind] || [kind, "k-mod"];
  return el("span", { class: `kind ${cls}`, text: label });
};

const place = (path, line, column) =>
  [path, line, column].filter((part) => part !== undefined && part !== 0).join(":");

// ---- Tabs --------------------------------------------------------------

function selectTab(name) {
  for (const tab of ["explore", "review"]) {
    const selected = tab === name;
    const button = $(`tab-${tab}`);
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = selected ? 0 : -1;
    $(tab).hidden = !selected;
  }
}
$("tab-explore").addEventListener("click", () => selectTab("explore"));
$("tab-review").addEventListener("click", () => selectTab("review"));
$("tabs").addEventListener("keydown", (event) => {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const next = $("tab-explore").getAttribute("aria-selected") === "true" ? "review" : "explore";
  selectTab(next);
  $(`tab-${next}`).focus();
});

// ---- Open a project ----------------------------------------------------

function stat(value, label) {
  return el("span", { class: "stat" }, el("strong", { text: String(value) }), ` ${label}`);
}

async function openProject() {
  const path = await open({ directory: true, title: "Choose a project folder" });
  if (!path) return;
  const summary = await busy("Indexing the project…", () => invoke("open_project", { path }));
  if (!summary) return;
  $("project").textContent = path;
  $("project").title = path;
  $("project-chip").hidden = false;
  $("welcome").hidden = true;
  $("tabs").hidden = false;
  selectTab("explore");
  $("stats").replaceChildren(
    stat(summary.files, "files"),
    stat(summary.symbols, "symbols"),
    stat(summary.calls, "calls"),
    stat(summary.calls_inferred, "linked"));
  resetReview();
  const problems = summary.warnings.length + summary.skipped.length;
  status(problems
    ? `Indexed, with ${problems} warning(s): some files could not be read and are not in the index.`
    : `Indexed ${summary.files} file(s). Pick a symbol to explore.`, problems ? "warn" : "ok");
  showDetailEmpty();
  await loadSymbols("");
  $("search").focus();
}
$("open").addEventListener("click", openProject);
$("open-welcome").addEventListener("click", openProject);

document.addEventListener("keydown", (event) => {
  const mod = event.ctrlKey || event.metaKey;
  if (mod && event.key.toLowerCase() === "o") { event.preventDefault(); openProject(); }
  if (mod && event.key.toLowerCase() === "k" && !$("tabs").hidden) {
    event.preventDefault();
    selectTab("explore");
    $("search").focus();
    $("search").select();
  }
});

// ---- Symbols -----------------------------------------------------------

let searchTimer;
let selectedId = null;
$("search").addEventListener("input", (event) => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => loadSymbols(event.target.value), 180);
});

async function loadSymbols(query) {
  const result = await busy("Searching…", () => invoke("symbols", { query }));
  if (!result) return;
  const list = $("symbols");
  list.replaceChildren(...result.symbols.map((s) =>
    el("li", {},
      el("button", {
        type: "button",
        class: s.id === selectedId ? "symbol selected" : "symbol",
        "data-id": s.id,
        onclick: () => showDetail(s.id),
      },
        kindTag(s.kind),
        el("span", { class: "symbol-text" },
          el("span", { class: "symbol-name", text: s.qualified_name }),
          el("span", { class: "symbol-loc", text: place(s.path, s.start_line) }))))));
  $("list-note").textContent = result.truncated
    ? "First 500 shown. Type to narrow."
    : `${result.symbols.length} symbol${result.symbols.length === 1 ? "" : "s"}`;
  if (result.skipped && result.skipped.length) {
    status(`Incomplete: ${result.skipped.length} path(s) could not be read and are not in this list.`, "warn");
  }
  if (!result.symbols.length) {
    list.replaceChildren(el("li", { class: "list-empty", text: query ? "No symbol matches." : "No symbols found in this project." }));
  }
  if (status && $("status").classList.contains("busy")) status("");
}

// ---- Detail ------------------------------------------------------------

function showDetailEmpty() {
  $("detail").replaceChildren(el("div", { class: "empty" },
    el("p", { text: "Pick a symbol on the left." }),
    el("p", { class: "muted", text: "You will see where it is, its signature, what it calls and what calls it, each with how it is known." })));
}

function edgeList(edges, outgoing) {
  if (!edges.length) {
    return el("p", { class: "muted", text: outgoing ? "No calls found in its body." : "No call sites are linked to it." });
  }
  return el("ul", { class: "edges" }, ...edges.map((e) => {
    const id = outgoing ? e.to_id : e.from_id;
    const name = outgoing ? e.to : e.from;
    const target = id
      ? el("button", { type: "button", class: "link", onclick: () => showDetail(id) }, el("code", { text: name }))
      : el("code", { class: "plain", text: name });
    return el("li", { class: "edge" },
      el("div", { class: "edge-main" },
        target,
        !e.to_id ? el("span", { class: "pill muted-pill", text: "unresolved" }) : null,
        evidenceTag(e.evidence)),
      el("div", { class: "edge-meta" },
        el("code", { class: "loc", text: place(e.path, e.line, e.column) }),
        el("span", { text: e.note })));
  }));
}

function section(title, count, body) {
  return el("section", { class: "card" },
    el("h3", {}, title, el("span", { class: "count", text: String(count) })),
    body);
}

async function showDetail(id) {
  const detail = await busy("Loading…", () => invoke("symbol_detail", { id }));
  if (!detail) return;
  status("");
  selectedId = id;
  for (const button of document.querySelectorAll(".symbol")) {
    button.classList.toggle("selected", button.dataset.id === id);
  }
  const { symbol, calls, called_by } = detail;
  const exported = symbol.exported === true
    ? el("span", { class: "pill", text: symbol.language === "rust" ? "pub" : "exported" })
    : null;
  const head = el("div", { class: "detail-head" },
    el("div", { class: "detail-title" }, kindTag(symbol.kind), el("h2", {}, el("code", { text: symbol.qualified_name }))),
    el("div", { class: "detail-sub" },
      el("code", { class: "loc", text: `${symbol.path}  ·  lines ${symbol.start_line}–${symbol.end_line}` }),
      exported,
      evidenceTag(symbol.evidence)));
  const parts = [head];
  if (symbol.signature) parts.push(el("pre", { class: "signature", text: symbol.signature }));
  parts.push(
    section("Calls", calls.length, edgeList(calls, true)),
    section("Called from", called_by.length, edgeList(called_by, false)),
    el("p", { class: "footnote", text: "Calls are linked by name. Member calls other than this/self are not linked. A Rust path such as Vec::new() is linked only when that path is the owner of a project symbol. Self::f() is linked only from a method. JSX such as <Card /> is not a call. Calls inside macros are not found, so real usage can be wider." }));
  if (detail.skipped && detail.skipped.length) {
    parts.push(el("p", { class: "footnote", text: `Incomplete: ${detail.skipped.length} path(s) could not be read during this rescan.` }));
  }
  $("detail").replaceChildren(...parts);
  $("detail").scrollTop = 0;
}

// ---- Review ------------------------------------------------------------

const RECOMMENDATION = {
  RequestChanges: ["Request changes", "✕"],
  ReviewCarefully: ["Review carefully before approving", "!"],
  ApproveAfterChecks: ["Approve after checking the listed items", "?"],
  NoRuleFlagged: ["No rule flagged a risk", "✓"],
};

let shownReport = null;

function resetReview() {
  shownReport = null;
  $("review-result").replaceChildren(
    el("div", { class: "empty" },
      el("p", { text: "Review checks the change with fixed rules and the change-guard policy, and lists each risk with the evidence behind it." }),
      el("p", { class: "muted", text: "It does not run, build or test the code, and no AI is involved. A path inside the allowed scope is not proof the change is correct." }))
  );
}

$("review-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("run-review").disabled = true;
  const view = await busy("Reviewing the change…", () => invoke("evidence", { base: $("base").value }));
  $("run-review").disabled = false;
  if (!view) return;
  shownReport = view;
  renderReview(view.report);
  status(`Review done: ${view.report.review.findings.length} finding(s).`, "ok");
});

function renderReview(report) {
  const review = report.review || report;
  const [label, icon] = RECOMMENDATION[review.recommendation] || [review.recommendation, "•"];
  const counts = {};
  for (const f of review.findings) counts[f.severity] = (counts[f.severity] || 0) + 1;
  const short = review.changes.base_commit.slice(0, 7);
  const parts = [
    el("div", { class: `banner rec-${review.recommendation}` },
      el("span", { class: "banner-icon", "aria-hidden": "true", text: icon }),
      el("div", {},
        el("strong", { text: label }),
        el("p", { text: review.reason }),
        el("div", { class: "sev-counts" },
          ...["Blocker", "High", "Medium", "Info"].filter((s) => counts[s]).map((s) =>
            el("span", { class: `pill sev-${s.toLowerCase()}`, text: `${counts[s]} ${s.toLowerCase()}` }))))),
    el("p", { class: "muted", text: `Compared with ${review.changes.base} (${short}) · ${review.changes.files.length} file(s) changed` }),
  ];
  if (report.outcome) {
    const source = report.source && report.source.combined ? report.source.combined : {};
    parts.splice(1, 0, el("p", { class: "muted", text:
      `Outcome ${report.outcome.code}. Approval: no. Tests executed: ${report.verification.tests_executed}. Runtime coverage: ${report.verification.runtime_coverage}. Source ${source.status || "unknown"} ${source.digest || "none"}. HEAD does not describe uncommitted bytes. A digest does not authenticate a person.` }));
  }
  if (shownReport) {
    parts.push(el("p", {}, el("button", {
      class: "btn",
      type: "button",
      text: "Save report on this computer",
      onclick: () => {
        busy("Saving the report…", () => invoke("save_evidence", {
          markdown: shownReport.markdown,
          json: shownReport.json,
        })).then((message) => {
          if (message) status(message, "ok");
        });
      },
    })));
  }
  if (review.guard) {
    const guard = review.guard;
    const trust = guard.baseline_trust || "unknown";
    const applied = guard.enforcement_applied ? "enforcement applied" : "enforcement not applied";
    const line = guard.trusted_policy
      ? `Change guard: policy version ${guard.version}, ${guard.mode}, baseline trust ${trust}, ${applied}, ${guard.violations} violation(s), ${guard.in_scope} in scope. A path inside the allowed scope is not proof the change is correct. A discovered baseline is not independent owner approval.`
      : `Change guard: no trusted policy at this baseline, so nothing was authorised. This is not a pass. Baseline trust: ${trust}.`;
    parts.push(el("p", { class: "muted", text: line }));
    const arch = guard.architecture;
    if (arch) {
      const archLine = arch.configured
        ? `Architecture guard: ${arch.status}. ${arch.introduced} introduced, ${arch.existing} existing, ${arch.removed} removed, ${arch.unresolved + (arch.unresolved_omitted || 0)} unresolved, ${arch.not_checked} not checked, ${arch.incomplete} incomplete. A passing rule is not proof the software is correct or secure. No violation does not mean every import was checked.`
        : `Architecture guard: no architecture rules in the trusted policy. No import was checked. This is not a pass.`;
      parts.push(el("p", { class: "muted", text: archLine }));
      const rows = (arch.relationships || []).filter((row) => row.status !== "compliant").slice(0, 12);
      if (rows.length) {
        parts.push(el("ul", { class: "findings" }, ...rows.map((row) => {
          const where = row.line > 0 ? `${row.path}:${row.line}:${row.column}` : row.path;
          return el("li", { class: "finding" },
            el("div", { class: "finding-head" },
              el("span", { class: "pill", text: row.status }),
              row.rule_id ? el("code", { class: "rule", text: row.rule_id }) : null),
            el("p", { text: row.message }),
            el("code", { class: "loc", text: where }));
        })));
      }
    }
  }
  if (review.tests) {
    const tests = review.tests;
    parts.push(el("p", { class: "muted", text:
      `Tests: ${tests.tests_discovered} discovered, ${tests.tests_recommended} recommended, ${tests.tests_gaps || 0} verification gap(s), ${tests.tests_executed} executed. Results: ${tests.test_results}. Runtime coverage: ${tests.runtime_coverage}. ${tests.outcome_note}` }));
    const rows = (tests.recommendations || []).slice(0, 12);
    if (rows.length) {
      parts.push(el("ul", { class: "findings" }, ...rows.map((row) => {
        const why = (row.reasons && row.reasons[0] && row.reasons[0].message) || "";
        return el("li", { class: "finding" },
          el("div", { class: "finding-head" },
            el("span", { class: "pill", text: row.availability && row.availability !== "present" ? row.availability : (row.class || "") }),
            el("code", { class: "rule", text: row.path })),
          el("p", { text: why }));
      })));
    }
  }
  if (review.findings.length) {
    parts.push(el("ul", { class: "findings" }, ...review.findings.map((f) => {
      const card = el("li", { class: `finding sev-border-${f.severity.toLowerCase()}` },
        el("div", { class: "finding-head" },
          el("span", { class: `pill sev-${f.severity.toLowerCase()}`, text: f.severity.toLowerCase() }),
          el("code", { class: "rule", text: f.rule }),
          f.symbol ? el("code", { class: "plain", text: f.symbol }) : null,
          evidenceTag(f.evidence)),
        el("p", { text: f.message }),
        el("code", { class: "loc", text: place(f.path, f.line) }));
      if (f.sites.length) {
        card.append(el("details", {},
          el("summary", { text: `${f.sites.length} call site${f.sites.length === 1 ? "" : "s"}` }),
          edgeList(f.sites, true)));
      }
      return card;
    })));
  } else {
    parts.push(el("div", { class: "empty" }, el("p", { text: "No findings." })));
  }
  parts.push(el("ul", { class: "limits" }, ...review.limitations.map((l) => el("li", { text: l }))));
  $("review-result").replaceChildren(...parts);
}
