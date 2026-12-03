-- 「入馆即本地」标记：
--   local_only = 1 的书只读本地目录，缺章/缺图时不再回退到书源；
--   local_only = 0 的旧馆藏继续允许在线兜底，等补全后再切换。
ALTER TABLE library_books ADD COLUMN local_only INTEGER NOT NULL DEFAULT 0;
