//! How the panes of a tab share its room: a tree of splits over a unit square.

/// A part of the unit square.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Part {
    pub const ALL: Self = Self { x: 0., y: 0., width: 1., height: 1. };

    fn cut(self, down: bool, ratio: f32) -> (Self, Self) {
        if down {
            let height = self.height * ratio;
            let rest = Self { y: self.y + height, height: self.height - height, ..self };
            (Self { height, ..self }, rest)
        } else {
            let width = self.width * ratio;
            let rest = Self { x: self.x + width, width: self.width - width, ..self };
            (Self { width, ..self }, rest)
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Pane(u64),
    /// The second one is right of the first, or below it.
    Split { down: bool, ratio: f32, first: Box<Node>, second: Box<Node> },
}

/// A line between two panes which can be dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// What it divides.
    pub part: Part,
    pub down: bool,
    pub ratio: f32,
}

/// The least share of a pane.
const LEAST: f32 = 0.1;

impl Node {
    /// Every pane and its place.
    pub fn parts(&self) -> Vec<(u64, Part)> {
        let mut parts = Vec::new();
        self.visit(Part::ALL, &mut |id, part| parts.push((id, part)), &mut |_| ());
        parts
    }

    /// Every line between panes, in a fixed order.
    pub fn borders(&self) -> Vec<Border> {
        let mut borders = Vec::new();
        self.visit(Part::ALL, &mut |_, _| (), &mut |border| borders.push(border));
        borders
    }

    fn visit(
        &self,
        part: Part,
        pane: &mut dyn FnMut(u64, Part),
        border: &mut dyn FnMut(Border),
    ) {
        match self {
            Self::Pane(id) => pane(*id, part),
            Self::Split { down, ratio, first, second } => {
                border(Border { part, down: *down, ratio: *ratio });
                let (a, b) = part.cut(*down, *ratio);
                first.visit(a, pane, border);
                second.visit(b, pane, border);
            },
        }
    }

    pub fn part(&self, id: u64) -> Option<Part> {
        self.parts().into_iter().find(|(pane, _)| *pane == id).map(|(_, part)| part)
    }

    /// Give half of a pane's room to a new one.
    pub fn split(&mut self, id: u64, new: u64, down: bool) {
        match self {
            Self::Pane(pane) if *pane == id => {
                let (first, second) = (Box::new(Self::Pane(id)), Box::new(Self::Pane(new)));
                *self = Self::Split { down, ratio: 0.5, first, second };
            },
            Self::Pane(_) => (),
            Self::Split { first, second, .. } => {
                first.split(id, new, down);
                second.split(id, new, down);
            },
        }
    }

    /// Take a pane away; its neighbour gets the room. Returns the pane to go to,
    /// or `None` if `id` is the only one or unknown.
    pub fn remove(&mut self, id: u64) -> Option<u64> {
        let Self::Split { first, second, .. } = self else { return None };
        let is = |node: &Self| matches!(node, Self::Pane(pane) if *pane == id);
        let heir = if is(first) {
            second
        } else if is(second) {
            first
        } else {
            return first.remove(id).or_else(|| second.remove(id));
        };
        *self = (**heir).clone();
        self.parts().first().map(|(pane, _)| *pane)
    }

    /// Drag the border at this place of [`Self::borders`] to a point.
    pub fn drag(&mut self, index: usize, x: f32, y: f32) {
        let mut left = index;
        self.drag_in(Part::ALL, &mut left, x, y);
    }

    fn drag_in(&mut self, part: Part, left: &mut usize, x: f32, y: f32) -> bool {
        let Self::Split { down, ratio, first, second } = self else { return false };
        if *left == 0 {
            let at = if *down { (y - part.y) / part.height } else { (x - part.x) / part.width };
            if at.is_finite() {
                *ratio = at.clamp(LEAST, 1. - LEAST);
            }
            return true;
        }
        *left -= 1;
        let (a, b) = part.cut(*down, *ratio);
        first.drag_in(a, left, x, y) || second.drag_in(b, left, x, y)
    }

    /// The pane next to `id`, the one facing its middle if there are several.
    pub fn neighbour(&self, id: u64, direction: Direction) -> Option<u64> {
        let from = self.part(id)?;
        let (x, y) = (from.x + from.width / 2., from.y + from.height / 2.);
        let near = 0.001;
        let (x, y) = match direction {
            Direction::Left => (from.x - near, y),
            Direction::Right => (from.x + from.width + near, y),
            Direction::Up => (x, from.y - near),
            Direction::Down => (x, from.y + from.height + near),
        };
        self.parts().into_iter().find(|(_, part)| part.contains(x, y)).map(|(pane, _)| pane)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 on the left; on the right 2 above 3.
    fn three() -> Node {
        let mut node = Node::Pane(1);
        node.split(1, 2, false);
        node.split(2, 3, true);
        node
    }

    #[test]
    fn panes_fill_the_square() {
        let node = three();
        let parts = node.parts();
        assert_eq!(parts.iter().map(|part| part.0).collect::<Vec<_>>(), [1, 2, 3]);
        let area: f32 = parts.iter().map(|(_, part)| part.width * part.height).sum();
        assert!((area - 1.).abs() < 1e-5);
        assert_eq!(node.part(3).unwrap(), Part { x: 0.5, y: 0.5, width: 0.5, height: 0.5 });
        assert_eq!(node.borders().len(), 2);
    }

    #[test]
    fn neighbours_are_found() {
        let node = three();
        assert_eq!(node.neighbour(2, Direction::Left), Some(1));
        assert_eq!(node.neighbour(2, Direction::Down), Some(3));
        assert_eq!(node.neighbour(3, Direction::Up), Some(2));
        assert_eq!(node.neighbour(1, Direction::Right), Some(3));
        assert_eq!(node.neighbour(1, Direction::Left), None);
    }

    #[test]
    fn borders_are_dragged_within_limits() {
        let mut node = three();
        node.drag(1, 0.9, 0.25);
        assert_eq!(node.part(2).unwrap().height, 0.25);
        assert_eq!(node.part(1).unwrap().width, 0.5);
        node.drag(0, 5., 0.);
        assert!((node.part(1).unwrap().width - 0.9).abs() < 1e-5);
        assert!((node.borders()[0].ratio - 0.9).abs() < 1e-5);
        node.drag(9, 0., 0.);
    }

    #[test]
    fn a_closed_pane_leaves_its_room() {
        let mut node = three();
        assert_eq!(node.remove(9), None);
        assert_eq!(node.remove(3), Some(2));
        assert_eq!(node.part(2).unwrap().height, 1.);
        assert_eq!(node.remove(1), Some(2));
        assert_eq!(node, Node::Pane(2));
        assert_eq!(node.remove(2), None);
    }
}
