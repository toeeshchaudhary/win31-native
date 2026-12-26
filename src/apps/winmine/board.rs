//! Minesweeper rules.

use crate::apps::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    Flag,
    Question,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub mine: bool,
    pub open: bool,
    pub mark: Mark,
    /// Mines in the surrounding cells.
    pub around: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing opened yet; the mines are only laid by the first click.
    Ready,
    Playing,
    Won,
    Lost,
}

pub struct Board {
    pub w: usize,
    pub h: usize,
    mines: usize,
    pub cells: Vec<Cell>,
    pub state: State,
    /// Mines that were stepped on.
    pub exploded: Vec<usize>,
}

impl Board {
    pub fn new(w: usize, h: usize, mines: usize) -> Self {
        let cell = Cell { mine: false, open: false, mark: Mark::None, around: 0 };
        let cells = vec![cell; w * h];
        let mines = mines.min(w * h - 1);
        Self { w, h, mines, cells, state: State::Ready, exploded: Vec::new() }
    }

    pub fn over(&self) -> bool {
        matches!(self.state, State::Won | State::Lost)
    }

    /// Mines not yet flagged; negative with too many flags.
    pub fn remaining(&self) -> i32 {
        let flags = self.cells.iter().filter(|c| c.mark == Mark::Flag).count();
        self.mines as i32 - flags as i32
    }

    pub fn neighbours(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        let rows = y.saturating_sub(1)..=(y + 1).min(h - 1);
        rows.flat_map(move |ny| {
            (x.saturating_sub(1)..=(x + 1).min(w - 1)).map(move |nx| ny * w + nx)
        })
        .filter(move |n| *n != i)
    }

    /// Lays the mines away from `first` and, if there is room, from the cells around it.
    fn lay_mines(&mut self, first: usize, rng: &mut Rng) {
        let mut near: Vec<usize> = self.neighbours(first).collect();
        let mut free: Vec<usize> =
            (0..self.cells.len()).filter(|i| *i != first && !near.contains(i)).collect();
        rng.shuffle(&mut free);
        rng.shuffle(&mut near);
        free.extend(near);
        for i in free.into_iter().take(self.mines) {
            self.cells[i].mine = true;
            for n in self.neighbours(i) {
                self.cells[n].around += 1;
            }
        }
    }

    /// Opens a cell and, if no mines are near it, everything around it.
    pub fn open(&mut self, i: usize, rng: &mut Rng) {
        if self.over() || self.cells[i].open || self.cells[i].mark == Mark::Flag {
            return;
        }
        if self.state == State::Ready {
            self.lay_mines(i, rng);
            self.state = State::Playing;
        }
        self.uncover(i);
        self.check_end();
    }

    fn uncover(&mut self, i: usize) {
        let mut todo = vec![i];
        while let Some(i) = todo.pop() {
            let cell = &mut self.cells[i];
            if cell.open || cell.mark == Mark::Flag {
                continue;
            }
            cell.open = true;
            cell.mark = Mark::None;
            if cell.mine {
                self.exploded.push(i);
            } else if cell.around == 0 {
                todo.extend(self.neighbours(i));
            }
        }
    }

    fn check_end(&mut self) {
        if !self.exploded.is_empty() {
            self.state = State::Lost;
        } else if self.cells.iter().all(|c| c.open || c.mine) {
            self.state = State::Won;
            for cell in self.cells.iter_mut().filter(|c| c.mine) {
                cell.mark = Mark::Flag;
            }
        }
    }

    /// Opens everything around an open number that has all its flags.
    pub fn chord(&mut self, i: usize) {
        let cell = self.cells[i];
        let flags = self.neighbours(i).filter(|n| self.cells[*n].mark == Mark::Flag).count();
        if self.state != State::Playing || !cell.open || flags != usize::from(cell.around) {
            return;
        }
        for n in self.neighbours(i) {
            self.uncover(n);
        }
        self.check_end();
    }

    /// Changes the mark of a covered cell: none, flag and, if enabled, question mark.
    pub fn cycle_mark(&mut self, i: usize, questions: bool) {
        if self.over() || self.cells[i].open {
            return;
        }
        let mark = &mut self.cells[i].mark;
        *mark = match *mark {
            Mark::None => Mark::Flag,
            Mark::Flag if questions => Mark::Question,
            _ => Mark::None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board in play with the given mines.
    fn rigged(rows: &[&str]) -> Board {
        let mines: Vec<bool> = rows.concat().bytes().map(|c| c == b'*').collect();
        let count = mines.iter().filter(|m| **m).count();
        let mut b = Board::new(rows[0].len(), rows.len(), count);
        b.state = State::Playing;
        for i in (0..mines.len()).filter(|i| mines[*i]) {
            b.cells[i].mine = true;
            for n in b.neighbours(i) {
                b.cells[n].around += 1;
            }
        }
        b
    }

    fn opened(b: &Board) -> usize {
        b.cells.iter().filter(|c| c.open).count()
    }

    #[test]
    fn first_click_opens_an_empty_area() {
        for (w, h, mines) in [(9, 9, 10), (16, 16, 40), (30, 16, 99)] {
            for seed in 0..50 {
                let mut rng = Rng::new(seed);
                let first = rng.below(w * h);
                let mut b = Board::new(w, h, mines);
                b.open(first, &mut rng);
                assert_eq!(b.cells.iter().filter(|c| c.mine).count(), mines);
                assert_eq!((b.cells[first].around, b.cells[first].mine), (0, false));
                assert!(b.neighbours(first).all(|n| b.cells[n].open));
                for i in 0..w * h {
                    let near = b.neighbours(i).filter(|n| b.cells[*n].mine).count();
                    assert_eq!(usize::from(b.cells[i].around), near);
                }
            }
        }
    }

    #[test]
    fn crowded_boards_still_spare_the_first_click() {
        let mut b = Board::new(3, 3, 99);
        b.open(4, &mut Rng::new(1));
        assert_eq!((b.state, b.cells[4].around), (State::Won, 8));
    }

    #[test]
    fn flood_stops_at_numbers_and_flags() {
        let mut b = rigged(&[".....", ".....", "*****", "....."]);
        b.cycle_mark(0, false);
        b.open(4, &mut Rng::new(1));
        assert_eq!((opened(&b), b.state), (9, State::Playing));
        assert!(!b.cells[0].open && !b.cells[15].open);
        // A flagged cell cannot be opened until the flag is removed.
        b.open(0, &mut Rng::new(1));
        assert!(!b.cells[0].open);
        b.cycle_mark(0, false);
        b.open(0, &mut Rng::new(1));
        assert!(b.cells[0].open);
    }

    #[test]
    fn winning_flags_the_mines() {
        let mut b = rigged(&["*..", "..."]);
        b.open(2, &mut Rng::new(1));
        assert_eq!(b.state, State::Playing);
        b.open(3, &mut Rng::new(1));
        assert_eq!((b.state, b.remaining()), (State::Won, 0));
        b.cycle_mark(0, false);
        assert_eq!(b.cells[0].mark, Mark::Flag);
    }

    #[test]
    fn losing_ends_the_game() {
        let mut b = rigged(&["*..", "..."]);
        b.open(0, &mut Rng::new(1));
        assert_eq!((b.state, b.exploded.as_slice()), (State::Lost, &[0][..]));
        b.open(5, &mut Rng::new(1));
        assert!(!b.cells[5].open);
    }

    #[test]
    fn chords_need_the_right_number_of_flags() {
        let mut b = rigged(&["*..", "...", "..."]);
        b.open(4, &mut Rng::new(1));
        b.chord(4);
        assert_eq!(opened(&b), 1);
        b.cycle_mark(0, false);
        b.chord(4);
        assert_eq!(b.state, State::Won);
        // A misplaced flag is fatal.
        let mut b = rigged(&["*..", "...", "..."]);
        b.open(4, &mut Rng::new(1));
        b.cycle_mark(1, false);
        b.chord(4);
        assert_eq!(b.state, State::Lost);
    }

    #[test]
    fn marks_cycle() {
        let mut b = Board::new(9, 9, 10);
        b.cycle_mark(0, true);
        assert_eq!((b.cells[0].mark, b.remaining()), (Mark::Flag, 9));
        b.cycle_mark(0, true);
        assert_eq!((b.cells[0].mark, b.remaining()), (Mark::Question, 10));
        b.cycle_mark(0, true);
        assert_eq!(b.cells[0].mark, Mark::None);
    }
}
