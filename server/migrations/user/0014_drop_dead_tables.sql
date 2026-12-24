-- 清理没有任何代码引用的旧表：书架分组已从 UI/接口移除，搜索历史改存 localStorage，
-- 书籍更新记录也不再使用。不同用户库可能只应用过其中一部分，统一用 IF EXISTS。
DROP TABLE IF EXISTS book_groups;
DROP TABLE IF EXISTS search_history;
DROP TABLE IF EXISTS book_updates;
