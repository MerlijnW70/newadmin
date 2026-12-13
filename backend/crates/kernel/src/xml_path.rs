pub const MAX_XML_DEPTH: usize = 64;
pub const MAX_XML_ELEMENTS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlTooDeep;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlPath {
    max_depth: usize,
    path: String,
    starts: Vec<usize>,
}

impl XmlPath {
    pub fn new(max_depth: usize) -> XmlPath {
        XmlPath {
            max_depth,
            path: String::new(),
            starts: Vec::with_capacity(max_depth.min(MAX_XML_DEPTH)),
        }
    }

    pub fn open(&mut self, local_name: &str) -> Result<(), XmlTooDeep> {
        if self.starts.len() >= self.max_depth {
            return Err(XmlTooDeep);
        }
        self.starts.push(self.path.len());
        match self.starts.len() {
            1 => {}
            2 => self.path.push_str(local_name),
            _ => {
                self.path.push('/');
                self.path.push_str(local_name);
            }
        }
        Ok(())
    }

    pub fn close(&mut self) {
        if let Some(start) = self.starts.pop() {
            self.path.truncate(start);
        }
    }

    pub fn as_str(&self) -> &str {
        &self.path
    }

    pub fn depth(&self) -> usize {
        self.starts.len()
    }

    pub fn capacity(&self) -> usize {
        self.path.capacity()
    }
}
