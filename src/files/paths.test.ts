import { describe, expect, it } from "vitest";
import { baseName, isHeavyFolder, joinPath, parentPath } from "./paths";

describe("paths", () => {
  it("joins windows and posix paths", () => {
    expect(joinPath("windows", "C:\\a", "b")).toBe("C:\\a\\b");
    expect(joinPath("windows", "C:\\", "b")).toBe("C:\\b");
    expect(joinPath("posix", "/", "etc")).toBe("/etc");
    expect(joinPath("posix", "/home/dev", "my app")).toBe("/home/dev/my app");
  });

  it("finds the parent, or null at a root", () => {
    expect(parentPath("windows", "C:\\")).toBeNull();
    expect(parentPath("windows", "C:\\Users\\dev")).toBe("C:\\Users");
    expect(parentPath("windows", "C:\\Users")).toBe("C:\\");
    expect(parentPath("posix", "/home/dev")).toBe("/home");
    expect(parentPath("posix", "/home")).toBe("/");
    expect(parentPath("posix", "/")).toBeNull();
  });

  it("returns the last segment", () => {
    expect(baseName("windows", "D:\\terminux\\src\\App.tsx")).toBe("App.tsx");
    expect(baseName("posix", "/home/dev/app/")).toBe("app");
  });

  it("flags folders that must never auto-expand", () => {
    expect(isHeavyFolder("node_modules")).toBe(true);
    expect(isHeavyFolder(".git")).toBe(true);
    expect(isHeavyFolder("target")).toBe(true);
    expect(isHeavyFolder("dist")).toBe(true);
    expect(isHeavyFolder("src")).toBe(false);
  });
});
