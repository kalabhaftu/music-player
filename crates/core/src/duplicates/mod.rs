pub mod detector;
pub mod fingerprint;

pub use detector::{DuplicateDetector, ExactDuplicateGroup, ExactDuplicateGroupPage};
pub use fingerprint::{get_file_state, hash_file};

pub mod review;
