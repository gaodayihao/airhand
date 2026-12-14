import assert from "node:assert/strict";
import { test } from "node:test";
import type { FsEntry } from "../src/lib/api.ts";
import {
  classifyFileIcon,
  DEFAULT_FILE_SORT,
  formatMtime,
  nextFileSort,
  sortFsEntries,
} from "../src/lib/file_picker_utils.ts";

test("classifyFileIcon 覆盖常见文件后缀与目录/链接类型", () => {
  const cases: Array<[Pick<FsEntry, "name" | "kind">, string]> = [
    [{ name: "Photos", kind: "dir" }, "folder"],
    [{ name: "shortcut", kind: "link" }, "link"],
    [{ name: "avatar.PNG", kind: "file" }, "image"],
    [{ name: "clip.mp4", kind: "file" }, "video"],
    [{ name: "song.flac", kind: "file" }, "audio"],
    [{ name: "manual.pdf", kind: "file" }, "pdf"],
    [{ name: "report.docx", kind: "file" }, "word"],
    [{ name: "budget.xlsx", kind: "file" }, "excel"],
    [{ name: "slides.pptx", kind: "file" }, "ppt"],
    [{ name: "backup.tar.gz", kind: "file" }, "archive"],
    [{ name: "app.ts", kind: "file" }, "code"],
    [{ name: "Dockerfile", kind: "file" }, "code"],
    [{ name: "settings.yaml", kind: "file" }, "config"],
    [{ name: "notes.md", kind: "file" }, "text"],
    [{ name: "setup.exe", kind: "file" }, "executable"],
    [{ name: "release.apk", kind: "file" }, "android"],
    [{ name: "inter.woff2", kind: "file" }, "font"],
    [{ name: "local.sqlite", kind: "file" }, "database"],
    [{ name: ".gitignore", kind: "file" }, "other"],
    [{ name: "README", kind: "file" }, "other"],
    [{ name: "archive.unknownext", kind: "file" }, "other"],
  ];

  for (const [entry, expected] of cases) {
    assert.equal(classifyFileIcon(entry), expected, `entry=${entry.name}`);
  }
});

test("formatMtime 显示年月日与时分秒，空值返回短横线", () => {
  assert.equal(formatMtime(null), "—");
  assert.equal(formatMtime(undefined), "—");
  assert.equal(formatMtime(0), "—");

  const d = new Date(2026, 2, 5, 9, 4, 7);
  assert.equal(formatMtime(d.getTime()), "2026-03-05 09:04:07");
});

test("nextFileSort 切换排序字段与方向", () => {
  assert.deepEqual(DEFAULT_FILE_SORT, { field: "name", dir: "asc" });
  assert.deepEqual(nextFileSort({ field: "name", dir: "asc" }, "name"), { field: "name", dir: "desc" });
  assert.deepEqual(nextFileSort({ field: "name", dir: "desc" }, "name"), { field: "name", dir: "asc" });
  assert.deepEqual(nextFileSort({ field: "name", dir: "asc" }, "mtime"), { field: "mtime", dir: "desc" });
  assert.deepEqual(nextFileSort({ field: "mtime", dir: "desc" }, "mtime"), { field: "mtime", dir: "asc" });
  assert.deepEqual(nextFileSort({ field: "mtime", dir: "asc" }, "name"), { field: "name", dir: "asc" });
});

test("sortFsEntries 始终目录优先，支持按名称与按修改时间升降序", () => {
  const sample: FsEntry[] = [
    { name: "file10.txt", kind: "file", size: 10, mtime: 2000 },
    { name: "DirB", kind: "dir", size: 0, mtime: 1000 },
    { name: "file2.txt", kind: "file", size: 20, mtime: 3000 },
    { name: "dirA", kind: "dir", size: 0, mtime: 4000 },
    { name: "no_time.bin", kind: "file", size: 5, mtime: null },
  ];

  const byNameAsc = sortFsEntries(sample, { field: "name", dir: "asc" });
  assert.deepEqual(
    byNameAsc.map((e) => e.name),
    ["dirA", "DirB", "file2.txt", "file10.txt", "no_time.bin"],
  );

  const byNameDesc = sortFsEntries(sample, { field: "name", dir: "desc" });
  assert.deepEqual(
    byNameDesc.map((e) => e.name),
    ["DirB", "dirA", "no_time.bin", "file10.txt", "file2.txt"],
  );

  const byMtimeDesc = sortFsEntries(sample, { field: "mtime", dir: "desc" });
  assert.deepEqual(
    byMtimeDesc.map((e) => e.name),
    ["dirA", "DirB", "file2.txt", "file10.txt", "no_time.bin"],
  );

  const byMtimeAsc = sortFsEntries(sample, { field: "mtime", dir: "asc" });
  assert.deepEqual(
    byMtimeAsc.map((e) => e.name),
    ["DirB", "dirA", "no_time.bin", "file10.txt", "file2.txt"],
  );
});
