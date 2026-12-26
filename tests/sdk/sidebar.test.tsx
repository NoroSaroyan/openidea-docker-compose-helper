// Project the real archived contributions in the OpenIDEA workbench.
import { readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ContextMenuHost, hideContextMenu, showContextMenu } from "@/ui";
import { Icon } from "@/ui/icons";
import { useContributions, useMenuSlotItems } from "@/workbench/contributions";
import { createMemoryPluginsBackend, setPluginsBackend } from "../backend";
import { defineBuiltinUiPoints } from "../points";
import { localizeContributions, pickCatalogTag } from "../pluginText";
import { clearUiContributions, syncUiContributions } from "../projection";
import { usePlugins } from "../store";
import { pluginMenuItems } from "../uiPoints";
import { FRAME_TAG } from "../views/frame";
import { deliverViewMessage } from "../views/viewStore";

const root = process.env.COMPOSE_HELPER_ROOT;
const { id, commands, menus, views, first, icon, assets, commandAssets, locales, zhCatalog } =
  JSON.parse(readFileSync(`${root}/dist/window-fixture.json`, "utf8"));
const icons: [string, string][] = [...assets, ...commandAssets];
const title = "Docker Compose Helper";
let stop = () => {};

async function setup() {
  const runCommand = vi.fn(async () => null);
  const viewEvent = vi.fn(async () => {});
  const base = createMemoryPluginsBackend();
  const plugin = { ...(await base.list()).plugins[0]!, id, name: title, icon, hasCode: true, enabled: true,
    status: "inactive" as const, capabilities: [], version: "0.1.0" };
  setPluginsBackend({ ...base, runCommand, viewEvent, webPageUrl: async () => "about:blank",
    assets: async (_id, name) => icons.filter(([id]) => id.startsWith(name)) });
  const items = [...commands, ...menus, ...views];
  usePlugins.setState({ plugins: [plugin], ui: items });
  stop = defineBuiltinUiPoints();
  syncUiContributions(items, [plugin]);
  return { runCommand, viewEvent };
}

afterEach(() => {
  vi.restoreAllMocks();
  hideContextMenu();
  cleanup();
  clearUiContributions();
  stop();
  usePlugins.setState({ plugins: [], ui: [] });
  setPluginsBackend(null);
});

it("translates the action and right tool window using the shipped catalog", () => {
  expect(pickCatalogTag(locales[0].decl.tags, "zh-CN")).toBe("zh");
  const items = localizeContributions([...commands, ...views], { [id]: JSON.parse(zhCatalog[0][1]) });
  for (const item of items) expect(item.decl).toMatchObject({ title: "Docker Compose 助手" });
});

it("keeps all three nodes and their connector visible in the rendered tool window icon", async () => {
  await setup();
  const { container } = render(<Icon name={`ext:${id}/view-stack`} size={20} />);
  // OpenIDEA keeps the viewBox but replaces the outer SVG element.
  const shapes = container.querySelectorAll("svg rect, svg path");
  expect(shapes).toHaveLength(4);
  for (const shape of shapes) expect(shape.closest('[stroke]:not([stroke="none"])')).not.toBeNull();
});

it("shows a right tool window, forwards the bridge message and cleans up on disable", async () => {
  const { viewEvent } = await setup();
  const windowId = `plugin.${id}.stack`;
  const entry = useContributions.getState().toolWindows.get(windowId)!;
  expect(entry).toMatchObject({ title, anchor: "right", icon: `ext:${id}/view-stack` });
  expect(useMenuSlotItems.getState().slots.pluginTools).toContainEqual(expect.objectContaining({ action: `plugin.${id}.show` }));
  const response = JSON.stringify(first);
  deliverViewMessage(id, "stack", response);
  const Panel = entry.component;
  const component = render(<Panel id={entry.id} />);
  const frame = await screen.findByTitle(title) as HTMLIFrameElement;
  expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
  expect(frame.hasAttribute("allow")).toBe(false);
  const post = vi.spyOn(frame.contentWindow!, "postMessage").mockImplementation(() => {});
  fireEvent.load(frame);
  expect(post.mock.calls.some(([event]) => event.text === response)).toBe(true);
  const text = JSON.stringify({ action: "refresh" });
  window.dispatchEvent(new MessageEvent("message", { data: { tag: FRAME_TAG, text }, source: frame.contentWindow }));
  await waitFor(() => expect(viewEvent).toHaveBeenCalledWith(id, "stack", { kind: "message", text }, null, undefined));
  component.unmount();
  syncUiContributions([], []);
  expect(useContributions.getState().toolWindows.has(windowId)).toBe(false);
});

it.each(["projectView", "editorTab", "editor"] as const)("projects the %s command only for a single Compose file", async menu => {
  const { runCommand } = await setup();
  const path = "/p/deploy/docker-compose.yml";
  expect(pluginMenuItems(menu, ["/p/other.yaml"])).toEqual([]);
  expect(pluginMenuItems(menu, [path, "/p/compose.yml"])).toEqual([]);
  expect(pluginMenuItems(menu, [path], undefined, [true])).toEqual([]);
  for (const name of ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"]) {
    expect(pluginMenuItems(menu, [`/p/${name}`])).toHaveLength(1);
  }
  render(<ContextMenuHost />);
  act(() => showContextMenu({ x: 10, y: 10 }, pluginMenuItems(menu, [path])));
  fireEvent.click(screen.getByRole("menuitem", { name: /Docker Compose Helper/ }));
  if (menu === "editor") {
    expect(runCommand).toHaveBeenCalledWith(id, "show", null, null, []);
  } else {
    expect(runCommand).toHaveBeenCalledWith(id, "show", path, null, [path]);
  }
});
