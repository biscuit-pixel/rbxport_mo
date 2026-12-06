import { describe, expect, it } from "vitest";

import { TREE_ROOT } from "./types";
import { createMockBackend } from "./backend-mock";

describe("mock backend: zip files as playlists", () => {
  it("makes a playlist named after the zip, without .zip", async () => {
    const backend = createMockBackend({ trackCount: 5 });
    const made = await backend.importFolderPlaylist("/downloads/Friday Pack.zip", TREE_ROOT);
    expect(made).toMatchObject({ name: "Friday Pack", folder: true });
    expect((await backend.playlistTree()).some((n) => n.name === "Friday Pack")).toBe(true);
    // A loose file that is not a zip is still not a folder.
    const track = await backend.importFolderPlaylist("/downloads/song.mp3", TREE_ROOT);
    expect(track.folder).toBe(false);
  });

  it("asks for zip files and gives them back", async () => {
    const backend = createMockBackend({ trackCount: 5 });
    expect(await backend.pickZips("Choose ZIP files")).toEqual(["/Users/mock/Downloads/Mock Pack.zip"]);
  });
});
