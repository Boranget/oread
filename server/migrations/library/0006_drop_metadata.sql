-- 元数据只在书目录里存一份：`content.opf` / `oread.json` / `ComicInfo.xml`。
-- `library_books` 保留来源、馆藏状态、用量与查重指纹；书目字段不再落库。
ALTER TABLE library_books DROP COLUMN name;
ALTER TABLE library_books DROP COLUMN author;
ALTER TABLE library_books DROP COLUMN kind;
ALTER TABLE library_books DROP COLUMN cover_url;
ALTER TABLE library_books DROP COLUMN intro;
ALTER TABLE library_books DROP COLUMN language;
ALTER TABLE library_books DROP COLUMN publisher;
ALTER TABLE library_books DROP COLUMN pubdate;
ALTER TABLE library_books DROP COLUMN series_name;
ALTER TABLE library_books DROP COLUMN series_index;
