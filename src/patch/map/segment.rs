//! Design-space segments.

use truetype::{Tag, q32};

table! {
    @write
    /// A design-space segment.
    #[derive(Copy)]
    pub Record { // Design Space Segment
        tag   (Tag), // tag
        start (q32), // start
        end   (q32), // end
    }
}
