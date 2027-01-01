use crate::term::BufWrite as _;

// ccnest patch: for `merge_repaint`. how many characters have to be the same
// to find a place again, how many rows of the scrollback are searched, and
// how many frames after a resize are looked at.
const REPAINT_KEY: usize = 24;
const REPAINT_ROWS: usize = 400;
const REPAINT_CHECKS: u8 = 8;

// ccnest patch: what was there when the size changed, see `merge_repaint`.
#[derive(Clone, Debug)]
struct Repaint {
    // `total_scrolled_off` at that time: where the scrollback ended
    mark: u64,
    // the rows of the screen, already folded to the new size
    screen: Vec<crate::row::Row>,
    checks: u8,
}

// ccnest patch: the characters of some rows, without the spaces.
#[derive(Default)]
struct Text {
    chars: Vec<char>,
    // where each of the rows starts in `chars`
    starts: Vec<usize>,
}

impl Text {
    fn push(&mut self, row: &crate::row::Row) {
        self.starts.push(self.chars.len());
        row.push_chars(&mut self.chars);
    }

    // the place at or after `from` where `new` starts: where more of its
    // characters follow than anywhere else, and at least `REPAINT_KEY`.
    fn place_of(&self, new: &[char], from: usize) -> Option<usize> {
        // the Z algorithm: `same[i]` is how many characters from `i` on are
        // the same as at the start
        let all: Vec<char> =
            new.iter().chain(&self.chars[from..]).copied().collect();
        let mut same = vec![0; all.len()];
        let (mut start, mut end) = (0, 0);
        let mut best = (REPAINT_KEY - 1, None);
        for i in 1..all.len() {
            let mut n = 0;
            if i < end {
                n = same[i - start].min(end - i);
            }
            while i + n < all.len() && all[n] == all[i + n] {
                n += 1;
            }
            same[i] = n;
            if i + n > end {
                start = i;
                end = i + n;
            }
            if i >= new.len() {
                let n = n.min(new.len());
                if n > best.0 {
                    best = (n, Some(from + i - new.len()));
                } else if n == best.0 {
                    best.1 = None;
                }
            }
        }
        best.1
    }

    // which row the character `i` is in, and how many of that row come first
    fn find(&self, i: usize) -> (usize, usize) {
        let row = self.starts.partition_point(|start| *start <= i) - 1;
        (row, i - self.starts[row])
    }
}

#[derive(Clone, Debug)]
pub struct Grid {
    size: Size,
    pos: Pos,
    saved_pos: Pos,
    rows: Vec<crate::row::Row>,
    scroll_top: u16,
    scroll_bottom: u16,
    origin_mode: bool,
    saved_origin_mode: bool,
    scrollback: std::collections::VecDeque<crate::row::Row>,
    scrollback_len: usize,
    scrollback_offset: usize,
    total_scrolled_off: u64,
    // ccnest patch: the width this grid was created with, which is what
    // `scrollback_len` is meant for. see `scrollback_limit`.
    base_cols: u16,
    // ccnest patch: see `merge_repaint`.
    repaint: Option<Repaint>,
}

impl Grid {
    pub fn new(size: Size, scrollback_len: usize) -> Self {
        Self {
            size,
            pos: Pos::default(),
            saved_pos: Pos::default(),
            rows: vec![],
            scroll_top: 0,
            scroll_bottom: size.rows - 1,
            origin_mode: false,
            saved_origin_mode: false,
            scrollback: std::collections::VecDeque::new(),
            scrollback_len,
            scrollback_offset: 0,
            total_scrolled_off: 0,
            base_cols: size.cols,
            repaint: None,
        }
    }

    // ccnest patch: see the `base_cols` field.
    pub fn base_cols(&self) -> u16 {
        self.base_cols
    }

    // ccnest patch: for a grid which takes the place of an earlier one.
    pub fn set_base_cols(&mut self, cols: u16) {
        self.base_cols = cols;
    }

    pub fn allocate_rows(&mut self) {
        if self.rows.is_empty() {
            self.rows.extend(
                std::iter::repeat_with(|| {
                    crate::row::Row::new(self.size.cols)
                })
                .take(usize::from(self.size.rows)),
            );
        }
    }

    fn new_row(&self) -> crate::row::Row {
        crate::row::Row::new(self.size.cols)
    }

    pub fn clear(&mut self) {
        self.pos = Pos::default();
        self.saved_pos = Pos::default();
        for row in self.drawing_rows_mut() {
            row.clear(crate::attrs::Attrs::default());
        }
        self.scroll_top = 0;
        self.scroll_bottom = self.size.rows - 1;
        self.origin_mode = false;
        self.saved_origin_mode = false;
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn set_size(&mut self, size: Size) {
        // ccnest patch: a same-size resize is a no-op. Without this every
        // call walked all rows (`Row::resize`) and allocated a spare row.
        if size == self.size {
            return;
        }
        if size.cols != self.size.cols {
            for row in &mut self.rows {
                row.wrap(false);
            }
        }

        let old_rows = self.size.rows;
        self.size = size;
        for row in &mut self.rows {
            row.resize(size.cols, crate::cell::Cell::default());
        }
        self.rows.resize(usize::from(size.rows), self.new_row());
        self.clamp_rows(old_rows);
        self.col_clamp();
        // ccnest patch: the saved cursor has to stay on the screen too, or
        // the first character after restoring it panics.
        self.saved_pos.row = self.saved_pos.row.min(size.rows - 1);
        self.saved_pos.col = self.saved_pos.col.min(size.cols - 1);
    }

    // ccnest patch: like `set_size`, but when the width changes, rows
    // (including the ones in the scrollback) are folded again to fit instead
    // of being cut off on the right, and rows which don't fit anymore move to
    // the scrollback instead of being cut off at the bottom. only for the
    // normal screen: programs redraw the alternate screen themselves.
    pub fn set_size_reflow(&mut self, size: Size) {
        if size.cols == self.size.cols || size.cols < 2 {
            if self.scrollback_len > 0 && size.rows != self.size.rows {
                self.set_rows(size.rows);
            }
            self.set_size(size);
            return;
        }

        let old_size = self.size;
        let old_scrollback = self.scrollback.len();
        self.size = size;

        // a line which starts in the scrollback and ends on the screen is
        // always split between the two: ConPTY folds only what is on its
        // screen and repaints from there, so joining them would show the
        // rest of the line twice.
        if let Some(row) = self.scrollback.back_mut() {
            row.wrap(false);
        }

        let mut view_top = [crate::row::Mark {
            row: old_scrollback - self.scrollback_offset,
            col: 0,
        }];
        // the oldest rows are dropped along the way: a narrow screen can hold
        // many times more rows than fit in the limit for a wide one.
        let limit = self.scrollback_limit();
        let mut scrollback = std::collections::VecDeque::new();
        let folded = crate::row::reflow(
            std::mem::take(&mut self.scrollback),
            size.cols,
            &mut view_top,
            None,
            |row| {
                if scrollback.len() == limit {
                    scrollback.pop_front();
                }
                scrollback.push_back(row);
            },
        );
        self.scrollback = scrollback;
        // rows which were evicted before stay counted
        self.total_scrolled_off =
            self.total_scrolled_off - old_scrollback as u64 + folded as u64;
        if self.scrollback_offset > 0 {
            self.scrollback_offset =
                (folded - view_top[0].row).min(self.scrollback.len());
        }

        let old_pos = [self.pos, self.saved_pos];
        let mut marks = old_pos.map(|pos| crate::row::Mark {
            row: usize::from(pos.row),
            col: usize::from(pos.col),
        });
        let mut rows = vec![];
        crate::row::reflow(
            std::mem::take(&mut self.rows),
            size.cols,
            &mut marks,
            Some(0),
            |row| rows.push(row),
        );
        self.rows = rows;
        let moved = self.fit_rows(size.rows, marks[0].row);

        let new_pos = |mark: crate::row::Mark, old: Pos| {
            // one past the last column is only valid right after a character
            // was written there
            let past_end = old.col >= old_size.cols;
            let max_col = size.cols - u16::from(!past_end);
            let row = mark
                .row
                .saturating_sub(moved)
                .min(usize::from(size.rows) - 1);
            let col = mark.col.min(usize::from(max_col));
            Pos {
                // both are limited by a u16 from `size`
                row: row.try_into().unwrap(),
                col: col.try_into().unwrap(),
            }
        };
        self.pos = new_pos(marks[0], old_pos[0]);
        self.saved_pos = new_pos(marks[1], old_pos[1]);

        self.clamp_rows(old_size.rows);
    }

    // ccnest patch: changes only the number of rows. nothing is lost, and
    // nothing comes back from the scrollback, which is what ConPTY does too.
    // the scroll region keeps its row numbers as far as they still exist
    // (`clamp_rows`): programs which use one set it again after a resize.
    fn set_rows(&mut self, count: u16) {
        let old_rows = self.size.rows;
        self.size.rows = count;
        let moved = self.fit_rows(count, usize::from(self.pos.row));
        for pos in [&mut self.pos, &mut self.saved_pos] {
            let row = usize::from(pos.row).saturating_sub(moved);
            // it only gets smaller, so it still fits in a u16
            pos.row = row.try_into().unwrap();
            pos.row = pos.row.min(count - 1);
        }
        self.clamp_rows(old_rows);
    }

    // ccnest patch: makes `self.rows` exactly `count` rows long: blank rows
    // below the cursor go first, then rows from the top move to the
    // scrollback. missing rows are added at the bottom. returns how many rows
    // were taken from the top.
    fn fit_rows(&mut self, count: u16, cursor_row: usize) -> usize {
        let height = usize::from(count);
        while self.rows.len() > height
            && self.rows.len() - 1 > cursor_row
            && self.rows.last().map_or(false, crate::row::Row::is_blank)
        {
            self.rows.pop();
        }
        let moved = self.rows.len().saturating_sub(height);
        let rest = self.rows.split_off(moved);
        for row in std::mem::replace(&mut self.rows, rest) {
            self.push_scrollback(row);
        }
        self.rows.resize(height, self.new_row());
        moved
    }

    // ccnest patch: adds a row which left the screen at the top to the
    // scrollback. the view stays on the same rows if it is scrolled back.
    fn push_scrollback(&mut self, row: crate::row::Row) {
        if self.scrollback_len == 0 {
            return;
        }
        self.scrollback.push_back(row);
        self.total_scrolled_off += 1;
        let limit = self.scrollback_limit();
        while self.scrollback.len() > limit {
            self.scrollback.pop_front();
        }
        if self.scrollback_offset > 0 {
            self.scrollback_offset =
                self.scrollback.len().min(self.scrollback_offset + 1);
        }
    }

    // ccnest patch: call this right after the size changed, if the program is
    // expected to write the end of its output again. see `merge_repaint`.
    pub fn expect_repaint(&mut self) {
        if self.scrollback_len > 0 {
            self.repaint = Some(Repaint {
                mark: self.total_scrolled_off,
                screen: self.rows.clone(),
                checks: REPAINT_CHECKS,
            });
        }
    }

    // ccnest patch: whatever is written from now on is not a repaint.
    pub fn forget_repaint(&mut self) {
        self.repaint = None;
    }

    // ccnest patch: call this at the end of each frame. after a resize, Claude
    // Code writes the end of the conversation again from the top left corner,
    // folded to the new width. that starts either with rows which are in the
    // scrollback already, so that they are there twice, or somewhere below
    // the old top of the screen, so that the rows above are overwritten and
    // lost. this finds the place where the new text starts in the old one,
    // and takes the rows from there on out of the scrollback, or adds the
    // rows before it. returns whether anything changed.
    pub fn merge_repaint(&mut self) -> bool {
        let Some(mut repaint) = self.repaint.take() else {
            return false;
        };
        let held = self.scrollback.len();
        let Some(after) = self
            .total_scrolled_off
            .checked_sub(repaint.mark)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return false;
        };
        if repaint.checks == 0
            || after > held
            || after > 4 * usize::from(self.size.rows)
        {
            return false;
        }
        repaint.checks -= 1;

        let edge = held - after;
        let mut new = Text::default();
        for row in self.scrollback.range(edge..).chain(&self.rows) {
            new.push(row);
        }
        let first = edge.saturating_sub(REPAINT_ROWS);
        let mut old = Text::default();
        for row in self.scrollback.range(first..edge) {
            old.push(row);
        }
        let old_edge = old.chars.len();
        for row in &repaint.screen {
            old.push(row);
        }

        if new.chars.len() < REPAINT_KEY {
            self.repaint = Some(repaint);
            return false;
        }
        // while the screen still starts the way it did, it is most likely not
        // written again yet. only rows below are looked at then: when the same
        // row is printed again and again, the end of the scrollback looks
        // like a repaint, and taking rows out of it would lose them.
        let screen = &old.chars[old_edge..];
        let same = screen.len().min(REPAINT_KEY);
        let from = if new.chars.starts_with(&screen[..same]) {
            old_edge
        } else {
            0
        };
        let changed = match old.place_of(&new.chars, from) {
            Some(at) if at == old_edge => false,
            // it starts below the old top: keep the rows above
            Some(at) if at > old_edge => {
                let (row, n) = old.find(at);
                let mut rows = repaint.screen.clone();
                rows.truncate(row - (edge - first) + 1);
                if let Some(row) = rows.last_mut() {
                    row.cut(n);
                }
                self.insert_scrollback(edge, rows);
                true
            }
            // it starts in the scrollback, and all of the rest is there again
            Some(at)
                if new.chars.starts_with(&old.chars[at..old_edge]) =>
            {
                let (row, n) = old.find(at);
                self.cut_scrollback(first + row, n, edge);
                true
            }
            // not found, found more than once, or only a part of it is written
            // again: too little is known to change anything.
            _ => false,
        };
        if changed {
            repaint.mark = self.total_scrolled_off;
            repaint.screen = self.rows.clone();
        }
        self.repaint = Some(repaint);
        changed
    }

    // ccnest patch: adds rows to the middle of the scrollback. the view stays
    // on the same rows if it is scrolled back.
    fn insert_scrollback(&mut self, at: usize, mut rows: Vec<crate::row::Row>) {
        while rows.last().map_or(false, crate::row::Row::is_blank) {
            rows.pop();
        }
        let rest = self.scrollback.split_off(at);
        if self.scrollback_offset > rest.len() {
            self.scrollback_offset += rows.len();
        }
        self.total_scrolled_off += rows.len() as u64;
        self.scrollback.extend(rows);
        if let Some(row) = self.scrollback.back_mut() {
            row.wrap(false);
        }
        self.scrollback.extend(rest);
        let limit = self.scrollback_limit();
        while self.scrollback.len() > limit {
            self.scrollback.pop_front();
        }
        self.scrollback_offset =
            self.scrollback_offset.min(self.scrollback.len());
    }

    // ccnest patch: removes the rows from `from` up to `to` from the
    // scrollback, except for the first `keep` characters of the first one.
    fn cut_scrollback(&mut self, mut from: usize, keep: usize, to: usize) {
        if keep > 0 {
            self.scrollback[from].cut(keep);
            from += 1;
        } else if from > 0 {
            self.scrollback[from - 1].wrap(false);
        }
        let held = self.scrollback.len();
        if self.scrollback_offset > held - from {
            self.scrollback_offset -= to - from;
        } else {
            // a view which starts in the removed rows moves down to the rows
            // which replace them
            self.scrollback_offset = self.scrollback_offset.min(held - to);
        }
        self.scrollback.drain(from..to);
        self.total_scrolled_off -= (to - from) as u64;
    }

    // ccnest patch: how many rows the scrollback can hold. a row of the width
    // this grid was created with takes several rows on a narrower screen, so
    // more of them are allowed there: about as much text, and memory, as
    // before.
    fn scrollback_limit(&self) -> usize {
        let scaled = self.scrollback_len.saturating_mul(self.base_cols.into())
            / usize::from(self.size.cols.max(1));
        scaled.max(self.scrollback_len)
    }

    // ccnest patch: the part of `set_size` which fits the scroll region and
    // the cursor to the new number of rows, shared with `set_size_reflow`.
    fn clamp_rows(&mut self, old_rows: u16) {
        let size = self.size;
        if self.scroll_bottom == old_rows - 1 {
            self.scroll_bottom = size.rows - 1;
        }
        if self.scroll_bottom >= size.rows {
            self.scroll_bottom = size.rows - 1;
        }
        if self.scroll_bottom < self.scroll_top {
            self.scroll_top = 0;
        }

        self.row_clamp_top(false);
        self.row_clamp_bottom(false);
    }

    pub fn pos(&self) -> Pos {
        self.pos
    }

    pub fn set_pos(&mut self, mut pos: Pos) {
        if self.origin_mode {
            pos.row = pos.row.saturating_add(self.scroll_top);
        }
        self.pos = pos;
        self.row_clamp_top(self.origin_mode);
        self.row_clamp_bottom(self.origin_mode);
        self.col_clamp();
    }

    pub fn save_cursor(&mut self) {
        self.saved_pos = self.pos;
        self.saved_origin_mode = self.origin_mode;
    }

    pub fn restore_cursor(&mut self) {
        self.pos = self.saved_pos;
        self.origin_mode = self.saved_origin_mode;
    }

    pub fn visible_rows(&self) -> impl Iterator<Item = &crate::row::Row> {
        let scrollback_len = self.scrollback.len();
        let rows_len = self.rows.len();
        self.scrollback
            .iter()
            .skip(scrollback_len - self.scrollback_offset)
            .chain(
                self.rows
                    .iter()
                    .take(rows_len.saturating_sub(self.scrollback_offset)),
            )
    }

    pub fn drawing_rows(&self) -> impl Iterator<Item = &crate::row::Row> {
        self.rows.iter()
    }

    pub fn drawing_rows_mut(
        &mut self,
    ) -> impl Iterator<Item = &mut crate::row::Row> {
        self.rows.iter_mut()
    }

    pub fn visible_row(&self, row: u16) -> Option<&crate::row::Row> {
        self.visible_rows().nth(usize::from(row))
    }

    pub fn drawing_row(&self, row: u16) -> Option<&crate::row::Row> {
        self.drawing_rows().nth(usize::from(row))
    }

    pub fn drawing_row_mut(
        &mut self,
        row: u16,
    ) -> Option<&mut crate::row::Row> {
        self.drawing_rows_mut().nth(usize::from(row))
    }

    pub fn current_row_mut(&mut self) -> &mut crate::row::Row {
        self.drawing_row_mut(self.pos.row)
            // we assume self.pos.row is always valid
            .unwrap()
    }

    pub fn visible_cell(&self, pos: Pos) -> Option<&crate::cell::Cell> {
        self.visible_row(pos.row).and_then(|r| r.get(pos.col))
    }

    pub fn drawing_cell(&self, pos: Pos) -> Option<&crate::cell::Cell> {
        self.drawing_row(pos.row).and_then(|r| r.get(pos.col))
    }

    pub fn drawing_cell_mut(
        &mut self,
        pos: Pos,
    ) -> Option<&mut crate::cell::Cell> {
        self.drawing_row_mut(pos.row)
            .and_then(|r| r.get_mut(pos.col))
    }

    pub fn scrollback_len(&self) -> usize {
        self.scrollback_len
    }

    pub fn scrollback(&self) -> usize {
        self.scrollback_offset
    }

    /// Total number of rows ever pushed from the live grid into scrollback.
    /// Unaffected by scrollback eviction at the capacity cap. Only grows,
    /// except when the width changes or a repaint is merged: then it moves by
    /// as many rows as the scrollback gained or lost by being folded again or
    /// merged, so it is never less than the number of rows held.
    /// Always 0 for grids created with `scrollback_len == 0` (alternate grid).
    pub fn total_scrolled_off(&self) -> u64 {
        self.total_scrolled_off
    }

    /// Number of rows currently held in the scrollback buffer.
    pub fn scrollback_rows(&self) -> usize {
        self.scrollback.len()
    }

    pub fn set_scrollback(&mut self, rows: usize) {
        self.scrollback_offset = rows.min(self.scrollback.len());
    }

    pub fn write_contents(&self, contents: &mut String) {
        let mut wrapping = false;
        for row in self.visible_rows() {
            row.write_contents(contents, 0, self.size.cols, wrapping);
            if !row.wrapped() {
                contents.push('\n');
            }
            wrapping = row.wrapped();
        }

        while contents.ends_with('\n') {
            contents.truncate(contents.len() - 1);
        }
    }

    pub fn write_contents_formatted(
        &self,
        contents: &mut Vec<u8>,
    ) -> crate::attrs::Attrs {
        crate::term::ClearAttrs::default().write_buf(contents);
        crate::term::ClearScreen::default().write_buf(contents);

        let mut prev_attrs = crate::attrs::Attrs::default();
        let mut prev_pos = Pos::default();
        let mut wrapping = false;
        for (i, row) in self.visible_rows().enumerate() {
            // we limit the number of cols to a u16 (see Size), so
            // visible_rows() can never return more rows than will fit
            let i = i.try_into().unwrap();
            let (new_pos, new_attrs) = row.write_contents_formatted(
                contents,
                0,
                self.size.cols,
                i,
                wrapping,
                Some(prev_pos),
                Some(prev_attrs),
            );
            prev_pos = new_pos;
            prev_attrs = new_attrs;
            wrapping = row.wrapped();
        }

        self.write_cursor_position_formatted(
            contents,
            Some(prev_pos),
            Some(prev_attrs),
        );

        prev_attrs
    }

    pub fn write_contents_diff(
        &self,
        contents: &mut Vec<u8>,
        prev: &Self,
        mut prev_attrs: crate::attrs::Attrs,
    ) -> crate::attrs::Attrs {
        let mut prev_pos = prev.pos;
        let mut wrapping = false;
        let mut prev_wrapping = false;
        for (i, (row, prev_row)) in
            self.visible_rows().zip(prev.visible_rows()).enumerate()
        {
            // we limit the number of cols to a u16 (see Size), so
            // visible_rows() can never return more rows than will fit
            let i = i.try_into().unwrap();
            let (new_pos, new_attrs) = row.write_contents_diff(
                contents,
                prev_row,
                0,
                self.size.cols,
                i,
                wrapping,
                prev_wrapping,
                prev_pos,
                prev_attrs,
            );
            prev_pos = new_pos;
            prev_attrs = new_attrs;
            wrapping = row.wrapped();
            prev_wrapping = prev_row.wrapped();
        }

        self.write_cursor_position_formatted(
            contents,
            Some(prev_pos),
            Some(prev_attrs),
        );

        prev_attrs
    }

    pub fn write_cursor_position_formatted(
        &self,
        contents: &mut Vec<u8>,
        prev_pos: Option<Pos>,
        prev_attrs: Option<crate::attrs::Attrs>,
    ) {
        let prev_attrs = prev_attrs.unwrap_or_default();
        // writing a character to the last column of a row doesn't wrap the
        // cursor immediately - it waits until the next character is actually
        // drawn. it is only possible for the cursor to have this kind of
        // position after drawing a character though, so if we end in this
        // position, we need to redraw the character at the end of the row.
        if prev_pos != Some(self.pos) && self.pos.col >= self.size.cols {
            let mut pos = Pos {
                row: self.pos.row,
                col: self.size.cols - 1,
            };
            if self
                .drawing_cell(pos)
                // we assume self.pos.row is always valid, and self.size.cols
                // - 1 is always a valid column
                .unwrap()
                .is_wide_continuation()
            {
                pos.col = self.size.cols - 2;
            }
            let cell =
                // we assume self.pos.row is always valid, and self.size.cols
                // - 2 must be a valid column because self.size.cols - 1 is
                // always valid and we just checked that the cell at
                // self.size.cols - 1 is a wide continuation character, which
                // means that the first half of the wide character must be
                // before it
                self.drawing_cell(pos).unwrap();
            if cell.has_contents() {
                if let Some(prev_pos) = prev_pos {
                    crate::term::MoveFromTo::new(prev_pos, pos)
                        .write_buf(contents);
                } else {
                    crate::term::MoveTo::new(pos).write_buf(contents);
                }
                cell.attrs().write_escape_code_diff(contents, &prev_attrs);
                contents.extend(cell.contents().as_bytes());
                prev_attrs.write_escape_code_diff(contents, cell.attrs());
            } else {
                // if the cell doesn't have contents, we can't have gotten
                // here by drawing a character in the last column. this means
                // that as far as i'm aware, we have to have reached here from
                // a newline when we were already after the end of an earlier
                // row. in the case where we are already after the end of an
                // earlier row, we can just write a few newlines, otherwise we
                // also need to do the same as above to get ourselves to after
                // the end of a row.
                let mut found = false;
                for i in (0..self.pos.row).rev() {
                    pos.row = i;
                    pos.col = self.size.cols - 1;
                    if self
                        .drawing_cell(pos)
                        // i is always less than self.pos.row, which we assume
                        // to be always valid, so it must also be valid.
                        // self.size.cols - 1 is always a valid col.
                        .unwrap()
                        .is_wide_continuation()
                    {
                        pos.col = self.size.cols - 2;
                    }
                    let cell = self
                        .drawing_cell(pos)
                        // i is always less than self.pos.row, which we assume
                        // to be always valid, so it must also be valid.
                        // self.size.cols - 2 is valid because self.size.cols
                        // - 1 is always valid, and col gets set to
                        // self.size.cols - 2 when the cell at self.size.cols
                        // - 1 is a wide continuation character, meaning that
                        // the first half of the wide character must be before
                        // it
                        .unwrap();
                    if cell.has_contents() {
                        if let Some(prev_pos) = prev_pos {
                            if prev_pos.row != i
                                || prev_pos.col < self.size.cols
                            {
                                crate::term::MoveFromTo::new(prev_pos, pos)
                                    .write_buf(contents);
                                cell.attrs().write_escape_code_diff(
                                    contents,
                                    &prev_attrs,
                                );
                                contents.extend(cell.contents().as_bytes());
                                prev_attrs.write_escape_code_diff(
                                    contents,
                                    cell.attrs(),
                                );
                            }
                        } else {
                            crate::term::MoveTo::new(pos).write_buf(contents);
                            cell.attrs().write_escape_code_diff(
                                contents,
                                &prev_attrs,
                            );
                            contents.extend(cell.contents().as_bytes());
                            prev_attrs.write_escape_code_diff(
                                contents,
                                cell.attrs(),
                            );
                        }
                        contents.extend(
                            "\n".repeat(usize::from(self.pos.row - i))
                                .as_bytes(),
                        );
                        found = true;
                        break;
                    }
                }

                // this can happen if you get the cursor off the end of a row,
                // and then do something to clear the end of the current row
                // without moving the cursor (IL, DL, ED, EL, etc). we know
                // there can't be something in the last column because we
                // would have caught that above, so it should be safe to
                // overwrite it.
                if !found {
                    pos = Pos {
                        row: self.pos.row,
                        col: self.size.cols - 1,
                    };
                    if let Some(prev_pos) = prev_pos {
                        crate::term::MoveFromTo::new(prev_pos, pos)
                            .write_buf(contents);
                    } else {
                        crate::term::MoveTo::new(pos).write_buf(contents);
                    }
                    contents.push(b' ');
                    // we know that the cell has no contents, but it still may
                    // have drawing attributes (background color, etc)
                    let end_cell = self
                        .drawing_cell(pos)
                        // we assume self.pos.row is always valid, and
                        // self.size.cols - 1 is always a valid column
                        .unwrap();
                    end_cell
                        .attrs()
                        .write_escape_code_diff(contents, &prev_attrs);
                    crate::term::SaveCursor::default().write_buf(contents);
                    crate::term::Backspace::default().write_buf(contents);
                    crate::term::EraseChar::new(1).write_buf(contents);
                    crate::term::RestoreCursor::default().write_buf(contents);
                    prev_attrs
                        .write_escape_code_diff(contents, end_cell.attrs());
                }
            }
        } else if let Some(prev_pos) = prev_pos {
            crate::term::MoveFromTo::new(prev_pos, self.pos)
                .write_buf(contents);
        } else {
            crate::term::MoveTo::new(self.pos).write_buf(contents);
        }
    }

    pub fn erase_all(&mut self, attrs: crate::attrs::Attrs) {
        for row in self.drawing_rows_mut() {
            row.clear(attrs);
        }
    }

    pub fn erase_all_forward(&mut self, attrs: crate::attrs::Attrs) {
        let pos = self.pos;
        for row in self.drawing_rows_mut().skip(usize::from(pos.row) + 1) {
            row.clear(attrs);
        }

        self.erase_row_forward(attrs);
    }

    pub fn erase_all_backward(&mut self, attrs: crate::attrs::Attrs) {
        let pos = self.pos;
        for row in self.drawing_rows_mut().take(usize::from(pos.row)) {
            row.clear(attrs);
        }

        self.erase_row_backward(attrs);
    }

    pub fn erase_row(&mut self, attrs: crate::attrs::Attrs) {
        self.current_row_mut().clear(attrs);
    }

    pub fn erase_row_forward(&mut self, attrs: crate::attrs::Attrs) {
        let size = self.size;
        let pos = self.pos;
        let row = self.current_row_mut();
        for col in pos.col..size.cols {
            row.erase(col, attrs);
        }
    }

    pub fn erase_row_backward(&mut self, attrs: crate::attrs::Attrs) {
        let size = self.size;
        let pos = self.pos;
        let row = self.current_row_mut();
        for col in 0..=pos.col.min(size.cols - 1) {
            row.erase(col, attrs);
        }
    }

    pub fn insert_cells(&mut self, count: u16) {
        let size = self.size;
        let pos = self.pos;
        let wide = pos.col < size.cols
            && self
                .drawing_cell(pos)
                // we assume self.pos.row is always valid, and we know we are
                // not off the end of a row because we just checked pos.col <
                // size.cols
                .unwrap()
                .is_wide_continuation();
        let row = self.current_row_mut();
        for _ in 0..count {
            if wide {
                row.get_mut(pos.col).unwrap().set_wide_continuation(false);
            }
            row.insert(pos.col, crate::cell::Cell::default());
            if wide {
                row.get_mut(pos.col).unwrap().set_wide_continuation(true);
            }
        }
        row.truncate(size.cols);
    }

    pub fn delete_cells(&mut self, count: u16) {
        let size = self.size;
        let pos = self.pos;
        let row = self.current_row_mut();
        for _ in 0..(count.min(size.cols - pos.col)) {
            row.remove(pos.col);
        }
        row.resize(size.cols, crate::cell::Cell::default());
    }

    pub fn erase_cells(&mut self, count: u16, attrs: crate::attrs::Attrs) {
        let size = self.size;
        let pos = self.pos;
        let row = self.current_row_mut();
        for col in pos.col..((pos.col.saturating_add(count)).min(size.cols)) {
            row.erase(col, attrs);
        }
    }

    pub fn insert_lines(&mut self, count: u16) {
        for _ in 0..count {
            self.rows.remove(usize::from(self.scroll_bottom));
            self.rows.insert(usize::from(self.pos.row), self.new_row());
            // self.scroll_bottom is maintained to always be a valid row
            self.rows[usize::from(self.scroll_bottom)].wrap(false);
        }
    }

    pub fn delete_lines(&mut self, count: u16) {
        for _ in 0..(count.min(self.size.rows - self.pos.row)) {
            self.rows
                .insert(usize::from(self.scroll_bottom) + 1, self.new_row());
            self.rows.remove(usize::from(self.pos.row));
        }
    }

    pub fn scroll_up(&mut self, count: u16) {
        for _ in 0..(count.min(self.size.rows - self.scroll_top)) {
            self.rows
                .insert(usize::from(self.scroll_bottom) + 1, self.new_row());
            let removed = self.rows.remove(usize::from(self.scroll_top));
            if !self.scroll_region_active() {
                self.push_scrollback(removed);
            }
        }
    }

    pub fn scroll_down(&mut self, count: u16) {
        for _ in 0..count {
            self.rows.remove(usize::from(self.scroll_bottom));
            self.rows
                .insert(usize::from(self.scroll_top), self.new_row());
            // self.scroll_bottom is maintained to always be a valid row
            self.rows[usize::from(self.scroll_bottom)].wrap(false);
        }
    }

    pub fn set_scroll_region(&mut self, top: u16, bottom: u16) {
        let bottom = bottom.min(self.size().rows - 1);
        if top < bottom {
            self.scroll_top = top;
            self.scroll_bottom = bottom;
        } else {
            self.scroll_top = 0;
            self.scroll_bottom = self.size().rows - 1;
        }
        self.pos.row = self.scroll_top;
        self.pos.col = 0;
    }

    fn in_scroll_region(&self) -> bool {
        self.pos.row >= self.scroll_top && self.pos.row <= self.scroll_bottom
    }

    fn scroll_region_active(&self) -> bool {
        self.scroll_top != 0 || self.scroll_bottom != self.size.rows - 1
    }

    pub fn set_origin_mode(&mut self, mode: bool) {
        self.origin_mode = mode;
        self.set_pos(Pos { row: 0, col: 0 });
    }

    pub fn row_inc_clamp(&mut self, count: u16) {
        let in_scroll_region = self.in_scroll_region();
        self.pos.row = self.pos.row.saturating_add(count);
        self.row_clamp_bottom(in_scroll_region);
    }

    pub fn row_inc_scroll(&mut self, count: u16) -> u16 {
        let in_scroll_region = self.in_scroll_region();
        self.pos.row = self.pos.row.saturating_add(count);
        let lines = self.row_clamp_bottom(in_scroll_region);
        if in_scroll_region {
            self.scroll_up(lines);
            lines
        } else {
            0
        }
    }

    pub fn row_dec_clamp(&mut self, count: u16) {
        let in_scroll_region = self.in_scroll_region();
        self.pos.row = self.pos.row.saturating_sub(count);
        self.row_clamp_top(in_scroll_region);
    }

    pub fn row_dec_scroll(&mut self, count: u16) {
        let in_scroll_region = self.in_scroll_region();
        // need to account for clamping by both row_clamp_top and by
        // saturating_sub
        let extra_lines = if count > self.pos.row {
            count - self.pos.row
        } else {
            0
        };
        self.pos.row = self.pos.row.saturating_sub(count);
        let lines = self.row_clamp_top(in_scroll_region);
        self.scroll_down(lines + extra_lines);
    }

    pub fn row_set(&mut self, i: u16) {
        self.pos.row = i;
        self.row_clamp();
    }

    pub fn col_inc(&mut self, count: u16) {
        self.pos.col = self.pos.col.saturating_add(count);
    }

    pub fn col_inc_clamp(&mut self, count: u16) {
        self.pos.col = self.pos.col.saturating_add(count);
        self.col_clamp();
    }

    pub fn col_dec(&mut self, count: u16) {
        self.pos.col = self.pos.col.saturating_sub(count);
    }

    pub fn col_tab(&mut self) {
        self.pos.col -= self.pos.col % 8;
        self.pos.col += 8;
        self.col_clamp();
    }

    pub fn col_set(&mut self, i: u16) {
        self.pos.col = i;
        self.col_clamp();
    }

    // ccnest patch: `pad` marks the row as ending in a padding cell, see
    // `Row::set_wrap_pad`.
    pub fn col_wrap(&mut self, width: u16, wrap: bool, pad: bool) {
        if self.pos.col > self.size.cols - width {
            let mut prev_pos = self.pos;
            self.pos.col = 0;
            let scrolled = self.row_inc_scroll(1);
            // ccnest patch: on a screen which is one row high the previous
            // row is in the scrollback by now, if there is one.
            if scrolled > prev_pos.row {
                if let Some(row) = self.scrollback.back_mut() {
                    row.wrap(wrap);
                    if pad {
                        row.set_wrap_pad();
                    }
                }
                return;
            }
            prev_pos.row -= scrolled;
            let new_pos = self.pos;
            let next = prev_pos.row + 1 == new_pos.row;
            let row = self
                .drawing_row_mut(prev_pos.row)
                // we assume self.pos.row is always valid, and so prev_pos.row
                // must be valid because it is always less than or equal to
                // self.pos.row
                .unwrap();
            row.wrap(wrap && next);
            if pad && next {
                row.set_wrap_pad();
            }
        }
    }

    fn row_clamp_top(&mut self, limit_to_scroll_region: bool) -> u16 {
        if limit_to_scroll_region && self.pos.row < self.scroll_top {
            let rows = self.scroll_top - self.pos.row;
            self.pos.row = self.scroll_top;
            rows
        } else {
            0
        }
    }

    fn row_clamp_bottom(&mut self, limit_to_scroll_region: bool) -> u16 {
        let bottom = if limit_to_scroll_region {
            self.scroll_bottom
        } else {
            self.size.rows - 1
        };
        if self.pos.row > bottom {
            let rows = self.pos.row - bottom;
            self.pos.row = bottom;
            rows
        } else {
            0
        }
    }

    fn row_clamp(&mut self) {
        if self.pos.row > self.size.rows - 1 {
            self.pos.row = self.size.rows - 1;
        }
    }

    fn col_clamp(&mut self) {
        if self.pos.col > self.size.cols - 1 {
            self.pos.col = self.size.cols - 1;
        }
    }
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct Pos {
    pub row: u16,
    pub col: u16,
}
