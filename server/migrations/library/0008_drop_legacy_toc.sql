-- 目录已完全以书目录（OPF spine / oread.json）为唯一权威，删除旧 TOC 表。
--
-- 旧数据已在升级前用一次性脚本回填进书目录；`library_content` / `library_images`
-- 已由 0004 删除。此后 `library.db` 只保留书目状态与采购单。
DROP TABLE IF EXISTS library_chapters;
