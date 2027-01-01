use crate::term::BufWrite as _;

#[derive(Clone, Debug)]
pub struct Row {
    cells: Vec<crate::cell::Cell>,
    wrapped: bool,
    // ccnest patch: the next row starts with a wide character which didn't
    // fit in the last column of this one, so the last cell is just padding
    // (empty, or the single space ConPTY writes there). used to put the line
    // back together when the width changes.
    wrap_pad: bool,
}

impl Row {
    pub fn new(cols: u16) -> Self {
        Self {
            cells: vec![crate::cell::Cell::default(); usize::from(cols)],
            wrapped: false,
            wrap_pad: false,
        }
    }

    fn cols(&self) -> u16 {
        self.cells
            .len()
            .try_into()
            // we limit the number of cols to a u16 (see Size)
            .unwrap()
    }

    pub fn clear(&mut self, attrs: crate::attrs::Attrs) {
        for cell in &mut self.cells {
            cell.clear(attrs);
        }
        self.wrap(false);
    }

    fn cells(&self) -> impl Iterator<Item = &crate::cell::Cell> {
        self.cells.iter()
    }

    pub fn get(&self, col: u16) -> Option<&crate::cell::Cell> {
        self.cells.get(usize::from(col))
    }

    pub fn get_mut(&mut self, col: u16) -> Option<&mut crate::cell::Cell> {
        self.cells.get_mut(usize::from(col))
    }

    pub fn insert(&mut self, i: u16, cell: crate::cell::Cell) {
        self.cells.insert(usize::from(i), cell);
        self.wrap(false);
    }

    pub fn remove(&mut self, i: u16) {
        self.clear_wide(i);
        self.cells.remove(usize::from(i));
        self.wrap(false);
    }

    pub fn erase(&mut self, i: u16, attrs: crate::attrs::Attrs) {
        let wide = self.cells[usize::from(i)].is_wide();
        self.clear_wide(i);
        self.cells[usize::from(i)].clear(attrs);
        if i == self.cols() - if wide { 2 } else { 1 } {
            self.wrap(false);
        }
    }

    pub fn truncate(&mut self, len: u16) {
        self.cells.truncate(usize::from(len));
        self.wrap(false);
        let last_cell = &mut self.cells[usize::from(len) - 1];
        if last_cell.is_wide() {
            last_cell.clear(*last_cell.attrs());
        }
    }

    pub fn resize(&mut self, len: u16, cell: crate::cell::Cell) {
        let was_longer = self.cells.len() > usize::from(len);
        // ccnest patch: `Vec::resize` alone would make room for twice as many
        // cells, for every row of the scrollback.
        self.cells
            .reserve_exact(usize::from(len).saturating_sub(self.cells.len()));
        self.cells.resize(usize::from(len), cell);
        self.wrap(false);
        // When shrinking, the cell that becomes the new last column may have
        // been the first half of a wide character whose continuation just
        // got truncated. Leaving it as-is causes Screen::text() to follow the
        // is_wide() branch and unwrap drawing_cell_mut(col + 1) → None.
        // Mirror Row::truncate's cleanup so the grid stays consistent.
        if was_longer && len > 0 {
            let last_cell = &mut self.cells[usize::from(len) - 1];
            if last_cell.is_wide() {
                last_cell.clear(*last_cell.attrs());
            }
        }
    }

    pub fn wrap(&mut self, wrap: bool) {
        self.wrapped = wrap;
        self.wrap_pad = false;
    }

    pub fn wrapped(&self) -> bool {
        self.wrapped
    }

    // ccnest patch: see the `wrap_pad` field. call this after `wrap`, which
    // clears it.
    pub fn set_wrap_pad(&mut self) {
        self.wrap_pad = true;
    }

    // ccnest patch: the number of cells up to the last visible character.
    fn text_len(&self) -> usize {
        self.cells
            .iter()
            .rposition(|cell| !cell.is_blank())
            .map_or(0, |i| i + 1)
    }

    // ccnest patch: whether there is no visible character in this row.
    pub fn is_blank(&self) -> bool {
        self.text_len() == 0
    }

    // ccnest patch: the cells with a visible character, and their columns.
    fn visible_cells(
        &self,
    ) -> impl Iterator<Item = (usize, &crate::cell::Cell)> {
        self.cells.iter().enumerate().filter(|(_, cell)| {
            !cell.is_blank() && !cell.is_wide_continuation()
        })
    }

    // ccnest patch: appends the characters of this row, without the spaces.
    pub fn push_chars(&self, chars: &mut Vec<char>) {
        for (_, cell) in self.visible_cells() {
            chars.extend(cell.chars());
        }
    }

    // ccnest patch: removes everything from the `n`th of the characters which
    // `push_chars` appends.
    pub fn cut(&mut self, mut n: usize) {
        let mut start = None;
        for (col, cell) in self.visible_cells() {
            if n == 0 {
                start = Some(col);
                break;
            }
            n = n.saturating_sub(cell.chars().len());
        }
        if let Some(start) = start {
            for cell in &mut self.cells[start..] {
                cell.clear(crate::attrs::Attrs::default());
            }
        }
        self.wrap(false);
    }

    // ccnest patch: how many cells of this row belong to the line which
    // continues on `next`, or `None` if the line ends here. the padding cell
    // is left out.
    fn continues_on(&self, next: &Self) -> Option<usize> {
        if self.wrap_pad
            && next.cells.first().map_or(false, crate::cell::Cell::is_wide)
        {
            Some(self.cells.len() - 1)
        } else if self.wrapped {
            Some(self.cells.len())
        } else {
            None
        }
    }

    pub fn clear_wide(&mut self, col: u16) {
        let cell = &self.cells[usize::from(col)];
        let other = if cell.is_wide() {
            &mut self.cells[usize::from(col + 1)]
        } else if cell.is_wide_continuation() {
            &mut self.cells[usize::from(col - 1)]
        } else {
            return;
        };
        other.clear(*other.attrs());
    }

    pub fn write_contents(
        &self,
        contents: &mut String,
        start: u16,
        width: u16,
        wrapping: bool,
    ) {
        let mut prev_was_wide = false;

        let mut prev_col = start;
        for (col, cell) in self
            .cells()
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            if cell.has_contents() {
                for _ in 0..(col - prev_col) {
                    contents.push(' ');
                }
                prev_col += col - prev_col;

                contents.push_str(&cell.contents());
                prev_col += if cell.is_wide() { 2 } else { 1 };
            }
        }
        if prev_col == start && wrapping {
            contents.push('\n');
        }
    }

    pub fn write_contents_formatted(
        &self,
        contents: &mut Vec<u8>,
        start: u16,
        width: u16,
        row: u16,
        wrapping: bool,
        prev_pos: Option<crate::grid::Pos>,
        prev_attrs: Option<crate::attrs::Attrs>,
    ) -> (crate::grid::Pos, crate::attrs::Attrs) {
        let mut prev_was_wide = false;
        let default_cell = crate::cell::Cell::default();

        let mut prev_pos = prev_pos.unwrap_or_else(|| {
            if wrapping {
                crate::grid::Pos {
                    row: row - 1,
                    col: self.cols(),
                }
            } else {
                crate::grid::Pos { row, col: start }
            }
        });
        let mut prev_attrs = prev_attrs.unwrap_or_default();

        let first_cell = &self.cells[usize::from(start)];
        if wrapping && first_cell == &default_cell {
            let default_attrs = default_cell.attrs();
            if &prev_attrs != default_attrs {
                default_attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *default_attrs;
            }
            contents.push(b' ');
            crate::term::Backspace::default().write_buf(contents);
            crate::term::EraseChar::new(1).write_buf(contents);
            prev_pos = crate::grid::Pos { row, col: 0 };
        }

        let mut erase: Option<(u16, &crate::attrs::Attrs)> = None;
        for (col, cell) in self
            .cells()
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            let pos = crate::grid::Pos { row, col };

            if let Some((prev_col, attrs)) = erase {
                if cell.has_contents() || cell.attrs() != attrs {
                    let new_pos = crate::grid::Pos { row, col: prev_col };
                    if wrapping
                        && prev_pos.row + 1 == new_pos.row
                        && prev_pos.col >= self.cols()
                    {
                        if new_pos.col > 0 {
                            contents.extend(
                                " ".repeat(usize::from(new_pos.col))
                                    .as_bytes(),
                            );
                        } else {
                            contents.extend(b" ");
                            crate::term::Backspace::default()
                                .write_buf(contents);
                        }
                    } else {
                        crate::term::MoveFromTo::new(prev_pos, new_pos)
                            .write_buf(contents);
                    }
                    prev_pos = new_pos;
                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }
                    crate::term::EraseChar::new(pos.col - prev_col)
                        .write_buf(contents);
                    erase = None;
                }
            }

            if cell != &default_cell {
                let attrs = cell.attrs();
                if cell.has_contents() {
                    if pos != prev_pos {
                        if !wrapping
                            || prev_pos.row + 1 != pos.row
                            || prev_pos.col
                                < self.cols() - u16::from(cell.is_wide())
                            || pos.col != 0
                        {
                            crate::term::MoveFromTo::new(prev_pos, pos)
                                .write_buf(contents);
                        }
                        prev_pos = pos;
                    }

                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }

                    prev_pos.col += if cell.is_wide() { 2 } else { 1 };
                    let cell_contents = cell.contents();
                    contents.extend(cell_contents.as_bytes());
                } else if erase.is_none() {
                    erase = Some((pos.col, attrs));
                }
            }
        }
        if let Some((prev_col, attrs)) = erase {
            let new_pos = crate::grid::Pos { row, col: prev_col };
            if wrapping
                && prev_pos.row + 1 == new_pos.row
                && prev_pos.col >= self.cols()
            {
                if new_pos.col > 0 {
                    contents.extend(
                        " ".repeat(usize::from(new_pos.col)).as_bytes(),
                    );
                } else {
                    contents.extend(b" ");
                    crate::term::Backspace::default().write_buf(contents);
                }
            } else {
                crate::term::MoveFromTo::new(prev_pos, new_pos)
                    .write_buf(contents);
            }
            prev_pos = new_pos;
            if &prev_attrs != attrs {
                attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *attrs;
            }
            crate::term::ClearRowForward::default().write_buf(contents);
        }

        (prev_pos, prev_attrs)
    }

    // while it's true that most of the logic in this is identical to
    // write_contents_formatted, i can't figure out how to break out the
    // common parts without making things noticeably slower.
    pub fn write_contents_diff(
        &self,
        contents: &mut Vec<u8>,
        prev: &Self,
        start: u16,
        width: u16,
        row: u16,
        wrapping: bool,
        prev_wrapping: bool,
        mut prev_pos: crate::grid::Pos,
        mut prev_attrs: crate::attrs::Attrs,
    ) -> (crate::grid::Pos, crate::attrs::Attrs) {
        let mut prev_was_wide = false;

        let first_cell = &self.cells[usize::from(start)];
        let prev_first_cell = &prev.cells[usize::from(start)];
        if wrapping
            && !prev_wrapping
            && first_cell == prev_first_cell
            && prev_pos.row + 1 == row
            && prev_pos.col
                >= self.cols() - u16::from(prev_first_cell.is_wide())
        {
            let first_cell_attrs = first_cell.attrs();
            if &prev_attrs != first_cell_attrs {
                first_cell_attrs
                    .write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *first_cell_attrs;
            }
            let mut cell_contents = prev_first_cell.contents();
            let need_erase = if cell_contents.is_empty() {
                cell_contents = " ".to_string();
                true
            } else {
                false
            };
            contents.extend(cell_contents.as_bytes());
            crate::term::Backspace::default().write_buf(contents);
            if prev_first_cell.is_wide() {
                crate::term::Backspace::default().write_buf(contents);
            }
            if need_erase {
                crate::term::EraseChar::new(1).write_buf(contents);
            }
            prev_pos = crate::grid::Pos { row, col: 0 };
        }

        let mut erase: Option<(u16, &crate::attrs::Attrs)> = None;
        for (col, (cell, prev_cell)) in self
            .cells()
            .zip(prev.cells())
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            let pos = crate::grid::Pos { row, col };

            if let Some((prev_col, attrs)) = erase {
                if cell.has_contents() || cell.attrs() != attrs {
                    let new_pos = crate::grid::Pos { row, col: prev_col };
                    if wrapping
                        && prev_pos.row + 1 == new_pos.row
                        && prev_pos.col >= self.cols()
                    {
                        if new_pos.col > 0 {
                            contents.extend(
                                " ".repeat(usize::from(new_pos.col))
                                    .as_bytes(),
                            );
                        } else {
                            contents.extend(b" ");
                            crate::term::Backspace::default()
                                .write_buf(contents);
                        }
                    } else {
                        crate::term::MoveFromTo::new(prev_pos, new_pos)
                            .write_buf(contents);
                    }
                    prev_pos = new_pos;
                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }
                    crate::term::EraseChar::new(pos.col - prev_col)
                        .write_buf(contents);
                    erase = None;
                }
            }

            if cell != prev_cell {
                let attrs = cell.attrs();
                if cell.has_contents() {
                    if pos != prev_pos {
                        if !wrapping
                            || prev_pos.row + 1 != pos.row
                            || prev_pos.col
                                < self.cols() - u16::from(cell.is_wide())
                            || pos.col != 0
                        {
                            crate::term::MoveFromTo::new(prev_pos, pos)
                                .write_buf(contents);
                        }
                        prev_pos = pos;
                    }

                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }

                    prev_pos.col += if cell.is_wide() { 2 } else { 1 };
                    contents.extend(cell.contents().as_bytes());
                } else if erase.is_none() {
                    erase = Some((pos.col, attrs));
                }
            }
        }
        if let Some((prev_col, attrs)) = erase {
            let new_pos = crate::grid::Pos { row, col: prev_col };
            if wrapping
                && prev_pos.row + 1 == new_pos.row
                && prev_pos.col >= self.cols()
            {
                if new_pos.col > 0 {
                    contents.extend(
                        " ".repeat(usize::from(new_pos.col)).as_bytes(),
                    );
                } else {
                    contents.extend(b" ");
                    crate::term::Backspace::default().write_buf(contents);
                }
            } else {
                crate::term::MoveFromTo::new(prev_pos, new_pos)
                    .write_buf(contents);
            }
            prev_pos = new_pos;
            if &prev_attrs != attrs {
                attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *attrs;
            }
            crate::term::ClearRowForward::default().write_buf(contents);
        }

        // if this row is going from wrapped to not wrapped, we need to erase
        // and redraw the last character to break wrapping. if this row is
        // wrapped, we need to redraw the last character without erasing it to
        // position the cursor after the end of the line correctly so that
        // drawing the next line can just start writing and be wrapped.
        if (!self.wrapped && prev.wrapped) || (!prev.wrapped && self.wrapped)
        {
            let end_pos = if self.cells[usize::from(self.cols() - 1)]
                .is_wide_continuation()
            {
                crate::grid::Pos {
                    row,
                    col: self.cols() - 2,
                }
            } else {
                crate::grid::Pos {
                    row,
                    col: self.cols() - 1,
                }
            };
            crate::term::MoveFromTo::new(prev_pos, end_pos)
                .write_buf(contents);
            prev_pos = end_pos;
            if !self.wrapped {
                crate::term::EraseChar::new(1).write_buf(contents);
            }
            let end_cell = &self.cells[usize::from(end_pos.col)];
            if end_cell.has_contents() {
                let attrs = end_cell.attrs();
                if &prev_attrs != attrs {
                    attrs.write_escape_code_diff(contents, &prev_attrs);
                    prev_attrs = *attrs;
                }
                contents.extend(end_cell.contents().as_bytes());
                prev_pos.col += if end_cell.is_wide() { 2 } else { 1 };
            }
        }

        (prev_pos, prev_attrs)
    }
}

// ccnest patch: a position which has to stay on the same character while the
// rows around it are folded again. `col` can be one past the last column (the
// cursor after a character was written there).
#[derive(Copy, Clone, Debug)]
pub struct Mark {
    pub row: usize,
    pub col: usize,
}

// ccnest patch: folds `rows` again so that they fit in `cols` columns (at
// least 2), and moves `marks` along. rows which were only split by the width
// are joined first. if `cursor` is given, it is the index in `marks` of the
// cursor: its line is never cut short before it, because ConPTY doesn't do
// that either. the new rows go to `push` one by one; returns how many.
pub fn reflow(
    rows: impl IntoIterator<Item = Row>,
    cols: u16,
    marks: &mut [Mark],
    cursor: Option<usize>,
    mut push: impl FnMut(Row),
) -> usize {
    let width = usize::from(cols);
    let mut count = 0;
    let old_marks = marks.to_vec();
    let mut rows = rows.into_iter().enumerate().peekable();
    while let Some((first, mut row)) = rows.next() {
        // where the cells of each of the old rows start in `line`
        let mut starts = vec![0];
        let mut line: Vec<crate::cell::Cell> = vec![];
        while let Some(used) =
            rows.peek().and_then(|(_, next)| row.continues_on(next))
        {
            row.cells.truncate(used);
            line.append(&mut row.cells);
            starts.push(line.len());
            // we just checked that there is a next row
            row = rows.next().unwrap().1;
        }
        let last = first + starts.len() - 1;
        let last_start = line.len();

        let mut len = last_start + row.text_len();
        if let Some(cursor) = cursor.map(|i| old_marks[i]) {
            if cursor.row == last {
                let col = (cursor.col + 1).min(row.cells.len());
                len = len.max(last_start + col);
            }
        }

        // the start of each of the new rows in `line`
        let mut new_starts = vec![0];
        let new_first = count;
        if first == last && len <= width {
            row.resize(cols, crate::cell::Cell::default());
            push(row);
        } else {
            line.append(&mut row.cells);
            let mut start = 0;
            while len - start > width {
                let mut end = start + width;
                let pad = line[end - 1].is_wide();
                if pad {
                    end -= 1;
                }
                let mut cells = line[start..end].to_vec();
                if pad {
                    let mut cell = crate::cell::Cell::default();
                    cell.clear(crate::attrs::Attrs {
                        bgcolor: line[end].bgcolor(),
                        ..crate::attrs::Attrs::default()
                    });
                    cells.push(cell);
                }
                push(Row {
                    cells,
                    wrapped: !pad,
                    wrap_pad: pad,
                });
                start = end;
                new_starts.push(start);
            }
            let mut row = Row {
                cells: line.split_off(start),
                wrapped: false,
                wrap_pad: false,
            };
            row.resize(cols, crate::cell::Cell::default());
            push(row);
        }
        count += new_starts.len();

        for (mark, old) in marks.iter_mut().zip(&old_marks) {
            if old.row < first || old.row > last {
                continue;
            }
            let i = old.row - first;
            let mut at = starts[i] + old.col;
            if let Some(next) = starts.get(i + 1) {
                at = at.min(*next);
            }
            // new_starts[0] is 0, so there is always at least one
            let i = new_starts.iter().rposition(|s| *s <= at).unwrap();
            mark.row = new_first + i;
            mark.col = at - new_starts[i];
        }
    }
    count
}
