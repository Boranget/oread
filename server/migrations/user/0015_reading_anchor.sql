-- 跨端阅读位置：块序号 + 列表条目 + 块内字符偏移。
-- SPA 与 /k 共用同一套语义块（`to_blocks`），页码和章内比例只用于显示/回退。
ALTER TABLE reading_progress ADD COLUMN anchor_block INTEGER;
ALTER TABLE reading_progress ADD COLUMN anchor_item INTEGER;
ALTER TABLE reading_progress ADD COLUMN anchor_offset INTEGER;

ALTER TABLE bookmarks ADD COLUMN anchor_block INTEGER;
ALTER TABLE bookmarks ADD COLUMN anchor_item INTEGER;
ALTER TABLE bookmarks ADD COLUMN anchor_offset INTEGER;
