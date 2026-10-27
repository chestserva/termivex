import { describe, expect, it } from "vitest";
import { keyFileName } from "./keyFileName";

// Mirrors key_export::key_file_name in Rust
describe("keyFileName", () => {
  it("keeps safe names and replaces the rest", () => {
    expect(keyFileName("adam")).toBe("adam");
    expect(keyFileName("prod server/root")).toBe("prod_server_root");
    expect(keyFileName("id_ed25519.work")).toBe("id_ed25519.work");
  });

  it("falls back to 'key' for empty labels", () => {
    expect(keyFileName("   ")).toBe("key");
    expect(keyFileName("///")).toBe("key");
  });
});
