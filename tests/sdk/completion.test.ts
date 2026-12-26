// Feed the packaged WASM results through OpenIDEA's editor alongside its
// built-in Compose support. The two sources must offer one effective choice.
import { readFileSync } from "node:fs";
import { expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  acceptCompletion, completionStatus, currentCompletions, setSelectedCompletion, startCompletion,
} from "@codemirror/autocomplete";
import { completionExtension } from "@/editor/lsp/completion";
import { showIntentions } from "@/editor/lsp/intentions";
import { closePopup, useLspPopup } from "@/editor/lsp/popupStore";
import { lspDoc } from "@/editor/lsp/lsp";
import { composeEditorExtension } from "@/features/services/composeEditor";
import { setInvokeRoute } from "@/platform/tauriCore";

vi.mock("@tauri-apps/api/core", async original => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  Channel: class {},
}));

type Example = { text: string; anchor: number; line: number; result: unknown; label: string; expected: string };
const cases: Example[] = JSON.parse(readFileSync(`${process.env.COMPOSE_HELPER_ROOT}/dist/completion-fixture.json`, "utf8"));

type Action = { path: string; before: string; after: string; at: { line: number; col: number }; action: { title: string } };
const actions: Action[] = JSON.parse(readFileSync(`${process.env.COMPOSE_HELPER_ROOT}/dist/action-fixture.json`, "utf8"));

it.each(actions)("previews only the intended edit for $action.title before applying it", async sample => {
  const { line, col } = sample.at;
  const oldLines = sample.before.split("\n");
  const newLines = sample.after.split("\n");
  const view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc: sample.before,
      selection: { anchor: oldLines.slice(0, line).reduce((n, s) => n + s.length + 1, col) },
      extensions: [lspDoc.of({ doc: 1, path: sample.path, language: "yaml", uiMode: "YAML", readOnly: false })],
    }),
  });
  setInvokeRoute(cmd => Promise.resolve(cmd === "lsp_code_actions" ? [sample.action] : null));
  try {
    await showIntentions(view);
    const popup = useLspPopup.getState().popup;
    if (popup?.kind !== "list") throw new Error("Missing editor action list");
    const item = popup.items.find(i => i.label === sample.action.title);
    if (!item) throw new Error("Missing Compose quick fix");
    expect(item.quickFix).toBe(true);
    const preview = await popup.preview?.(item, new AbortController().signal);
    if (preview?.kind !== "diff") throw new Error("No edit preview");
    expect(preview.note).toBeUndefined();
    const declaration = sample.action.title === "Declare volume store";
    expect(preview.lines.filter(l => l.kind === "removed").map(l => l.text))
      .toEqual(declaration ? [] : [oldLines[line]]);
    expect(preview.lines.filter(l => l.kind === "added").map(l => l.text))
      .toEqual(declaration ? ["volumes:", "  store: {}"] : [newLines[line]]);
    expect(view.state.doc.toString()).toBe(sample.before);
  } finally {
    closePopup();
    setInvokeRoute(null);
    view.destroy();
  }
});

it.each(cases)("offers $label once at line $line and replaces only the intended YAML token", async sample => {
  const doc = { doc: sample.line, path: "/p/compose.yaml", language: "yaml", uiMode: "YAML", readOnly: false };
  const view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc: sample.text,
      selection: { anchor: sample.anchor },
      extensions: [lspDoc.of(doc), composeEditorExtension(doc), completionExtension()],
    }),
  });
  let asked = false;
  setInvokeRoute(cmd => {
    if (cmd !== "lsp_completion") return Promise.resolve(null);
    asked = true;
    return Promise.resolve(sample.result);
  });
  try {
    startCompletion(view);
    await vi.waitFor(() => {
      expect(asked).toBe(true);
      expect(completionStatus(view.state)).toBe("active");
    });
    const labels = currentCompletions(view.state).map(c => c.label);
    expect(labels.filter(name => name === sample.label)).toEqual([sample.label]);
    view.dispatch({ effects: setSelectedCompletion(labels.indexOf(sample.label)) });
    // CodeMirror ignores acceptance during its initial interaction delay.
    await vi.waitFor(() => expect(acceptCompletion(view)).toBe(true));
    await vi.waitFor(() => expect(view.state.doc.toString()).toBe(sample.expected));
  } finally {
    setInvokeRoute(null);
    view.destroy();
  }
});
