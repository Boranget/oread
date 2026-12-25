//! 跨端阅读位置：章节内「块序号 + 列表条目 + 块内字符偏移」。
//!
//! SPA 与 `/k` 共用 `boranlib_ebook::html::to_blocks` 产出的语义块，所以块序号
//! 是两端都稳定的定位依据；页码受字号/视口影响，章内比例只是旧数据回退。
//! `offset` 以 Unicode 字符计（与 Rust `chars().count()` 一致），不要按字节存。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingAnchor {
    pub block: i64,
    #[serde(default)]
    pub item: i64,
    #[serde(default)]
    pub offset: i64,
}

impl ReadingAnchor {
    /// 负数一律视为非法锚点，返回 `None` 让调用方回退比例/页码。
    pub fn new(block: i64, item: i64, offset: i64) -> Option<Self> {
        (block >= 0 && item >= 0 && offset >= 0).then_some(Self {
            block,
            item,
            offset,
        })
    }

    /// 数据库/URL 里的三个可选分量 → 锚点；任一关键分量非法即整体作废。
    pub fn from_parts(block: Option<i64>, item: Option<i64>, offset: Option<i64>) -> Option<Self> {
        Self::new(block?, item.unwrap_or(0), offset.unwrap_or(0))
    }

    pub fn parts(self) -> (i64, i64, i64) {
        (self.block, self.item, self.offset)
    }

    /// 页面起始锚点是否不晚于目标锚点（用于把锚点落到“包含它的那一页”）。
    pub fn page_starts_at_or_before(self, target: Self) -> bool {
        (self.block, self.item, self.offset) <= (target.block, target.item, target.offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_negative_parts() {
        assert!(ReadingAnchor::new(-1, 0, 0).is_none());
        assert!(ReadingAnchor::new(0, -1, 0).is_none());
        assert!(ReadingAnchor::new(0, 0, -1).is_none());
        assert_eq!(
            ReadingAnchor::new(3, 1, 42),
            Some(ReadingAnchor {
                block: 3,
                item: 1,
                offset: 42
            })
        );
    }

    #[test]
    fn from_parts_defaults_item_and_offset() {
        assert_eq!(
            ReadingAnchor::from_parts(Some(2), None, None),
            Some(ReadingAnchor {
                block: 2,
                item: 0,
                offset: 0
            })
        );
        assert!(ReadingAnchor::from_parts(None, Some(0), Some(0)).is_none());
        assert!(ReadingAnchor::from_parts(Some(-1), None, None).is_none());
    }

    #[test]
    fn compares_in_block_item_offset_order() {
        let a = ReadingAnchor::new(1, 0, 5).unwrap();
        assert!(a.page_starts_at_or_before(ReadingAnchor::new(1, 0, 5).unwrap()));
        assert!(a.page_starts_at_or_before(ReadingAnchor::new(1, 0, 6).unwrap()));
        assert!(a.page_starts_at_or_before(ReadingAnchor::new(1, 1, 0).unwrap()));
        assert!(!ReadingAnchor::new(1, 1, 0)
            .unwrap()
            .page_starts_at_or_before(a));
        assert!(!a.page_starts_at_or_before(ReadingAnchor::new(0, 9, 9).unwrap()));
    }
}
