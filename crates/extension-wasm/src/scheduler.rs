use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Pending {
    tasks: Vec<(String, f64)>,
}

#[wasm_bindgen]
impl Pending {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self { tasks: Vec::new() }
    }

    pub fn update(&mut self, id: &str, priority: f64) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.0 == id) {
            task.1 = priority;
        } else {
            self.tasks.push((id.to_owned(), priority));
        }
    }

    pub fn cancel(&mut self, id: &str) -> bool {
        let Some(position) = self.tasks.iter().position(|task| task.0 == id) else {
            return false;
        };
        self.tasks.remove(position);
        true
    }

    pub fn take_next(&mut self) -> Option<String> {
        let (index, _) = self
            .tasks
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.1.total_cmp(&b.1))?;
        Some(self.tasks.remove(index).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_priority_and_cancel() {
        let mut queue = Pending::new();
        queue.update("one", 10.0);
        queue.update("two", 1.0);
        queue.update("three", -1.0);
        queue.update("one", 1.0);
        assert_eq!(queue.take_next().as_deref(), Some("three"));
        assert!(queue.cancel("two"));
        assert_eq!(queue.take_next().as_deref(), Some("one"));
        assert_eq!(queue.take_next(), None);
    }
}
