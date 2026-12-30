//! A draft can exist without a committed revision or an active worker.
//! Use the same check when the user requests a close and when asynchronous
//! work completes. It must be read-only: the second check cannot apply tools.
use super::*;

impl Desk {
    pub(crate) fn pending_canvas_draft(&self) -> Option<&'static str> {
        if self.typography.modal() {
            Some("请先应用或取消文字编辑")
        } else if self.filters.has_open_draft() {
            Some("请先应用或取消滤镜和颜色调整")
        } else if self.geometry.active() || self.geometry.modal() {
            Some("请先应用或取消当前变换")
        } else if self.repeat.active() {
            Some("请先应用或取消当前图案")
        } else if self.drafting.unstamped(self.projects.current.key) {
            Some("请先确认形状，或退出当前形状工具")
        } else if self.creative_fill_dirty() || self.gradient.modal()
            || self.patterns.modal() || self.bucket.modal()
        {
            Some("请先确认或取消当前填充")
        } else if self.selections.has_open_draft() {
            Some("请先确认或取消当前选区编辑")
        } else if self.paths.editing() || self.paths.modal() {
            Some("请先完成路径，Enter 结束或 Esc 放弃")
        } else if self.styles.modal() {
            Some("请先应用或取消图层样式")
        } else if self.scaling.modal() {
            Some("请先应用或取消缩放调整")
        } else if self.retouch.editing() || self.retouch.modal() {
            Some("请先完成或取消修饰操作")
        } else if self.aids.modal() || self.guides_captured() {
            Some("请先完成参考线或尺规设置")
        } else if self.measures.modal() || self.measure_captured() {
            Some("请先完成测量或注释操作")
        } else if self.edits.modal() && !self.edits.busy() {
            Some("请先确认或取消当前编辑")
        } else if self.actions.recording() || self.actions.modal() && !self.actions.busy() {
            Some("请先完成或取消动作")
        } else {
            None
        }
    }

    pub(crate) fn keep_canvas_draft(&mut self) -> bool {
        let Some(message) = self.pending_canvas_draft() else { return false; };
        self.message = message.into();
        self.context.request_repaint();
        true
    }
}
