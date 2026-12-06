-- 馆藏即本地：严格本地化的馆藏不再保留临时书源。
--
-- 早期入馆只改了 tier / local_only，`origin` / `origin_name` 还留着试读时的
-- 来源。读路径应当只认书目录，这里把残留清掉；旧馆藏 `local_only=0` 仍允许
-- 在线兜底，保持原样。
UPDATE library_books
SET origin = NULL, origin_name = NULL
WHERE tier = 'collection' AND local_only = 1;
