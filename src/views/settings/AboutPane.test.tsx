/**
 * @vitest-environment jsdom
 *
 * About in rbxport_mø: the version, a way to this edition's releases (it does
 * not update itself), and credit to rbxport with its support link kept.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { __setBackend } from "@/ipc/client";
import type { Backend } from "@/ipc/types";
import { AboutPane, RELEASES_URL, SUPPORT_URL, UPSTREAM_URL } from "./AboutPane";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

let host: HTMLDivElement;
let root: Root;
let openUrl: ReturnType<typeof vi.fn>;
let checkForUpdate: ReturnType<typeof vi.fn>;

function mount() {
  act(() => {
    root.render(<AboutPane />);
  });
}

const settle = () =>
  act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });

function section(): Element {
  const found = host.querySelector('section[aria-label="About"]');
  if (!found) throw new Error("no About section");
  return found;
}

function button(text: string): HTMLButtonElement {
  const found = Array.from(host.querySelectorAll("button")).find((b) => b.textContent?.includes(text));
  if (!found) throw new Error(`no ${text} button`);
  return found;
}

beforeEach(() => {
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  openUrl = vi.fn().mockResolvedValue(undefined);
  checkForUpdate = vi.fn();
  __setBackend({
    appVersion: () => Promise.resolve("1.11.0"),
    checkForUpdate,
    openUrl,
  } as unknown as Backend);
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  __setBackend(null);
});

describe("AboutPane", () => {
  it("shows the version and names the edition", async () => {
    mount();
    await settle();
    expect(host.querySelector('[data-testid="about-version"]')?.textContent).toContain("v1.11.0");
    expect(section().querySelector("h1")?.getAttribute("aria-label")).toBe("rbxport_mø");
  });

  it("sends updates to the GitHub releases instead of checking itself", async () => {
    mount();
    await settle();
    expect(host.textContent).not.toContain("Check for updates");
    act(() => button("Releases on GitHub").click());
    await settle();
    expect(openUrl).toHaveBeenCalledWith(RELEASES_URL);
    expect(checkForUpdate).not.toHaveBeenCalled();
  });

  it("credits rbxport and keeps its support link", async () => {
    mount();
    await settle();
    expect(section().textContent).toContain("rbxport by Chris Le (TRIODE)");
    act(() => button("Support rbxport").click());
    await settle();
    expect(openUrl).toHaveBeenCalledWith(SUPPORT_URL);
    act(() => button("rbxport on GitHub").click());
    await settle();
    expect(openUrl).toHaveBeenCalledWith(UPSTREAM_URL);
  });

  it("says it is unofficial and under the GPL", async () => {
    mount();
    await settle();
    expect(host.textContent).toContain("unofficial fork");
    expect(host.textContent).toContain("GNU General Public License");
  });
});
