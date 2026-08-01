use std::collections::VecDeque;

pub struct DepthQueue<T> {
    pub depth: u8,
    front: VecDeque<T>,
    back: VecDeque<T>,
}

impl<T> DepthQueue<T> {
    pub fn new() -> Self {
        DepthQueue {
            depth: 0,
            front: VecDeque::new(),
            back: VecDeque::new(),
        }
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.front.is_empty() && self.back.is_empty()
    }

    /// Push a value into the queue for the next depth level.
    pub fn push(&mut self, value: T) {
        self.back.push_back(value);
    }

    /// Pop a value from the current depth level. When the current depth is
    /// exhausted, swap in the next depth queue and increment `depth`.
    pub fn pop(&mut self) -> Option<T> {
        if let Some(v) = self.front.pop_front() {
            return Some(v);
        }

        if self.back.is_empty() {
            return None;
        }

        // Move to the next depth
        std::mem::swap(&mut self.front, &mut self.back);
        self.depth = self.depth.wrapping_add(1);

        self.front.pop_front()
    }

    pub fn depth(&self) -> u8 {
        self.depth
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_depth_queue_fifo_same_depth() {
        // Verify FIFO within the same depth level
        let mut q = DepthQueue::new();
        q.push(1);
        q.push(2);
        q.push(3);

        assert_eq!(q.pop(), Some(1)); // FIFO: first pushed, first popped
        assert_eq!(q.pop(), Some(2));
        assert_eq!(q.pop(), Some(3));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn test_depth_queue_depth_increment() {
        // Verify depth increments correctly when moving to next level
        let mut q = DepthQueue::new();
        assert_eq!(q.depth(), 0);

        q.push(1);
        q.push(2);

        assert_eq!(q.pop(), Some(1));
        assert_eq!(q.depth(), 1);
        assert_eq!(q.pop(), Some(2));
        assert_eq!(q.depth(), 1);

        q.push(3); // This goes into 'back' (next depth level)
        q.push(4);

        assert_eq!(q.pop(), Some(3)); // Pop should swap to next depth
        assert_eq!(q.depth(), 2); // Depth incremented
        assert_eq!(q.pop(), Some(4));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn test_depth_queue_multiple_depth_levels() {
        // Verify FIFO behavior across multiple depth levels
        let mut q = DepthQueue::new();

        // First depth: push 1, 2
        q.push(1);
        q.push(2);

        // Second depth: push 3, 4
        q.pop(); // Consume from first depth
        q.push(3); // This goes to 'back'
        q.push(4);

        q.pop(); // 2 from first depth

        // Now swap to second depth
        let third = q.pop(); // Should be 3 (first of second depth)
        assert_eq!(third, Some(3));
        assert_eq!(q.depth(), 2);

        assert_eq!(q.pop(), Some(4));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn test_depth_queue_is_empty() {
        let mut q = DepthQueue::new();
        assert!(q.is_empty());

        q.push(1);
        assert!(!q.is_empty());

        q.pop();
        assert!(q.is_empty());
    }
}
