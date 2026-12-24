-- 清理没有任何代码引用的旧表：RSS 源与公共设置从未接入当前产品。
-- 删掉后备份、迁移与排障不再扫描这些空壳表。
DROP TABLE IF EXISTS rss_sources;
DROP TABLE IF EXISTS public_settings;
