/** Default file name for an exported key; same rules as key_export::key_file_name (Rust). */
export function keyFileName(label: string): string {
  const cleaned = label.trim().replace(/[^A-Za-z0-9._-]/g, "_");
  return cleaned.replace(/[_.]/g, "") === "" ? "key" : cleaned;
}
