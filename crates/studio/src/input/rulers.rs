use super::*;
use mousedraw_rulers::Viewport;

impl Desk{
    pub(crate) fn ruler_intermediate(&mut self,point:InkPoint){
        self.paint.point(&mut self.editor,point);
    }
    pub(crate) fn cancel_ruler_drag(&mut self)->bool{
        if self.input.ruler_drag.take().is_none(){return false;}
        self.tracing.cancel_adjust();
        self.context.request_repaint();
        true
    }
    pub(crate) fn ruler_viewport(&self)->Viewport{
        let r=self.view.rect;
        let doc=|p|{let q=self.view.document(p);[q.x,q.y]};
        Viewport::new(doc(r.left_top()),doc(r.right_top()),doc(r.left_bottom()),[r.width(),r.height()])
    }
}
