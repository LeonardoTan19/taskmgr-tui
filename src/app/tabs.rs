use crate::ui::Tab;

pub(super) fn next(active: Tab, backwards: bool) -> Tab {
    let order = Tab::ORDER;
    let i = order.iter().position(|tab| *tab == active).unwrap();
    order[(i + if backwards { order.len() - 1 } else { 1 }) % order.len()]
}
