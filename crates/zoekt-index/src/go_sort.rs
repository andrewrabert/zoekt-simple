//! Go's unstable sort (pattern-defeating quicksort, as in `sort.Sort`,
//! `sort.Slice` and `slices.SortFunc` of Go 1.27).
//!
//! The order of equal elements depends on the algorithm, so result ordering
//! only matches Go when the same algorithm makes the same comparisons and
//! swaps. This is a line-by-line port of `pdqsort_func` and its helpers.

use std::cmp::Ordering;

/// Sorting with Go's algorithm.
pub trait GoSort<T> {
    /// Sorts with Go's unstable pdqsort; `compare(a, b) == Ordering::Less` is
    /// Go's `less(a, b)`.
    fn go_sort_by<F: FnMut(&T, &T) -> std::cmp::Ordering>(&mut self, compare: F);
}

impl<T> GoSort<T> for [T] {
    fn go_sort_by<F: FnMut(&T, &T) -> std::cmp::Ordering>(&mut self, compare: F) {
        let length = self.len();
        if length <= 1 {
            return;
        }
        let limit = Pdqsort::<T, F>::bit_length(length);
        Pdqsort {
            data: self,
            compare,
        }
        .sort(0, length, limit);
    }
}

/// Go's `sortedHint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortedHint {
    Unknown,
    Increasing,
    Decreasing,
}

/// The slice being sorted and its comparator (Go's `lessSwap`).
struct Pdqsort<'a, T, F> {
    data: &'a mut [T],
    compare: F,
}

impl<T, F: FnMut(&T, &T) -> Ordering> Pdqsort<'_, T, F> {
    const MAX_INSERTION: usize = 12;

    fn less(&mut self, i: usize, j: usize) -> bool {
        (self.compare)(&self.data[i], &self.data[j]) == Ordering::Less
    }

    fn swap(&mut self, i: usize, j: usize) {
        self.data.swap(i, j);
    }

    /// Go `bits.Len`.
    fn bit_length(value: usize) -> usize {
        (usize::BITS - value.leading_zeros()) as usize
    }

    /// Go `insertionSort_func`: sorts data[a:b].
    fn insertion_sort(&mut self, a: usize, b: usize) {
        for i in a + 1..b {
            let mut j = i;
            while j > a && self.less(j, j - 1) {
                self.swap(j, j - 1);
                j -= 1;
            }
        }
    }

    /// Go `siftDown_func`: the heap property on data[lo:hi], offset by first.
    fn sift_down(&mut self, lo: usize, hi: usize, first: usize) {
        let mut root = lo;
        loop {
            let mut child = 2 * root + 1;
            if child >= hi {
                break;
            }
            if child + 1 < hi && self.less(first + child, first + child + 1) {
                child += 1;
            }
            if !self.less(first + root, first + child) {
                return;
            }
            self.swap(first + root, first + child);
            root = child;
        }
    }

    /// Go `heapSort_func`.
    fn heap_sort(&mut self, a: usize, b: usize) {
        let first = a;
        let lo = 0;
        let hi = b - a;

        // Build heap with greatest element at top.
        for i in (0..=(hi - 1) / 2).rev() {
            self.sift_down(i, hi, first);
        }

        // Pop elements, largest first, into end of data.
        for i in (0..hi).rev() {
            self.swap(first, first + i);
            self.sift_down(lo, i, first);
        }
    }

    /// Go `pdqsort_func`: sorts data[a:b]; `limit` is the number of bad
    /// pivots allowed before falling back to heapsort.
    fn sort(&mut self, mut a: usize, mut b: usize, mut limit: usize) {
        let mut was_balanced = true;
        let mut was_partitioned = true;

        loop {
            let length = b - a;

            if length <= Self::MAX_INSERTION {
                self.insertion_sort(a, b);
                return;
            }

            // Fall back to heapsort if too many bad choices were made.
            if limit == 0 {
                self.heap_sort(a, b);
                return;
            }

            // If the last partitioning was imbalanced, break patterns.
            if !was_balanced {
                self.break_patterns(a, b);
                limit -= 1;
            }

            let (mut pivot, mut hint) = self.choose_pivot(a, b);
            if hint == SortedHint::Decreasing {
                self.reverse_range(a, b);
                // The pivot was pivot-a elements after the start; after
                // reversing it is pivot-a elements before the end.
                pivot = (b - 1) - (pivot - a);
                hint = SortedHint::Increasing;
            }

            // The slice is likely already sorted.
            if was_balanced
                && was_partitioned
                && hint == SortedHint::Increasing
                && self.partial_insertion_sort(a, b)
            {
                return;
            }

            // Probably many duplicates: partition into elements equal to and
            // greater than the pivot.
            if a > 0 && !self.less(a - 1, pivot) {
                a = self.partition_equal(a, b, pivot);
                continue;
            }

            let (mid, already_partitioned) = self.partition(a, b, pivot);
            was_partitioned = already_partitioned;

            let (left_len, right_len) = (mid - a, b - mid);
            let balance_threshold = length / 8;
            if left_len < right_len {
                was_balanced = left_len >= balance_threshold;
                self.sort(a, mid, limit);
                a = mid + 1;
            } else {
                was_balanced = right_len >= balance_threshold;
                self.sort(mid + 1, b, limit);
                b = mid;
            }
        }
    }

    /// Go `partition_func`: one quicksort partition around data[pivot].
    fn partition(&mut self, a: usize, b: usize, pivot: usize) -> (usize, bool) {
        self.swap(a, pivot);
        let (mut i, mut j) = (a + 1, b - 1);

        while i <= j && self.less(i, a) {
            i += 1;
        }
        while i <= j && !self.less(j, a) {
            j -= 1;
        }
        if i > j {
            self.swap(j, a);
            return (j, true);
        }
        self.swap(i, j);
        i += 1;
        j -= 1;

        loop {
            while i <= j && self.less(i, a) {
                i += 1;
            }
            while i <= j && !self.less(j, a) {
                j -= 1;
            }
            if i > j {
                break;
            }
            self.swap(i, j);
            i += 1;
            j -= 1;
        }
        self.swap(j, a);
        (j, false)
    }

    /// Go `partitionEqual_func`: elements equal to data[pivot], then greater.
    fn partition_equal(&mut self, a: usize, b: usize, pivot: usize) -> usize {
        self.swap(a, pivot);
        let (mut i, mut j) = (a + 1, b - 1);

        loop {
            while i <= j && !self.less(a, i) {
                i += 1;
            }
            while i <= j && self.less(a, j) {
                j -= 1;
            }
            if i > j {
                break;
            }
            self.swap(i, j);
            i += 1;
            j -= 1;
        }
        i
    }

    /// Go `partialInsertionSort_func`: true if data[a:b] ends up sorted.
    ///
    /// Like Go, the leftward shift runs down to index 1 of the whole slice,
    /// not to `a`.
    fn partial_insertion_sort(&mut self, a: usize, b: usize) -> bool {
        const MAX_STEPS: usize = 5;
        const SHORTEST_SHIFTING: usize = 50;

        let mut i = a + 1;
        for _ in 0..MAX_STEPS {
            while i < b && !self.less(i, i - 1) {
                i += 1;
            }

            if i == b {
                return true;
            }

            if b - a < SHORTEST_SHIFTING {
                return false;
            }

            self.swap(i, i - 1);

            // Shift the smaller one to the left.
            if i - a >= 2 {
                let mut j = i - 1;
                while j >= 1 {
                    if !self.less(j, j - 1) {
                        break;
                    }
                    self.swap(j, j - 1);
                    j -= 1;
                }
            }
            // Shift the greater one to the right.
            if b - i >= 2 {
                for j in i + 1..b {
                    if !self.less(j, j - 1) {
                        break;
                    }
                    self.swap(j, j - 1);
                }
            }
        }
        false
    }

    /// Go `breakPatterns_func`: scatters three elements using a xorshift
    /// generator seeded with the length.
    fn break_patterns(&mut self, a: usize, b: usize) {
        let length = b - a;
        if length >= 8 {
            let mut random = length as u64;
            let modulus = 1u64 << Self::bit_length(length);

            let middle = a + (length / 4) * 2;
            for idx in middle - 1..=middle + 1 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let mut other = (random & (modulus - 1)) as usize;
                if other >= length {
                    other -= length;
                }
                self.swap(idx, a + other);
            }
        }
    }

    /// Go `choosePivot_func`: a static pivot below 8 elements, median of
    /// three below 50, Tukey's ninther above.
    fn choose_pivot(&mut self, a: usize, b: usize) -> (usize, SortedHint) {
        const SHORTEST_NINTHER: usize = 50;
        const MAX_SWAPS: usize = 4 * 3;

        let l = b - a;
        let mut swaps = 0;
        let mut i = a + l / 4;
        let mut j = a + l / 4 * 2;
        let mut k = a + l / 4 * 3;

        if l >= 8 {
            if l >= SHORTEST_NINTHER {
                i = self.median_adjacent(i, &mut swaps);
                j = self.median_adjacent(j, &mut swaps);
                k = self.median_adjacent(k, &mut swaps);
            }
            // Find the median among i, j, k and store it into j.
            j = self.median(i, j, k, &mut swaps);
        }

        match swaps {
            0 => (j, SortedHint::Increasing),
            MAX_SWAPS => (j, SortedHint::Decreasing),
            _ => (j, SortedHint::Unknown),
        }
    }

    /// Go `order2_func`.
    fn order2(&mut self, a: usize, b: usize, swaps: &mut usize) -> (usize, usize) {
        if self.less(b, a) {
            *swaps += 1;
            return (b, a);
        }
        (a, b)
    }

    /// Go `median_func`.
    fn median(&mut self, a: usize, b: usize, c: usize, swaps: &mut usize) -> usize {
        let (a, b) = self.order2(a, b, swaps);
        let (b, _c) = self.order2(b, c, swaps);
        let (_a, b) = self.order2(a, b, swaps);
        b
    }

    /// Go `medianAdjacent_func`.
    fn median_adjacent(&mut self, a: usize, swaps: &mut usize) -> usize {
        self.median(a - 1, a, a + 1, swaps)
    }

    /// Go `reverseRange_func`.
    fn reverse_range(&mut self, a: usize, b: usize) {
        let mut i = a;
        let mut j = b - 1;
        while i < j {
            self.swap(i, j);
            i += 1;
            j -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic xorshift sequence, so each run sorts the same data.
    fn scrambled(length: usize, modulus: u64) -> Vec<u64> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % modulus
            })
            .collect()
    }

    fn assert_sorts_like_std(mut data: Vec<u64>) {
        let mut expected = data.clone();
        expected.sort_unstable();
        data.go_sort_by(|a, b| a.cmp(b));
        assert_eq!(data, expected);
    }

    #[test]
    fn empty_and_single_element_slices_are_unchanged() {
        let mut empty: Vec<u8> = Vec::new();
        empty.go_sort_by(|a, b| a.cmp(b));
        assert!(empty.is_empty());

        let mut single = vec![7];
        single.go_sort_by(|a, b| a.cmp(b));
        assert_eq!(single, vec![7]);
    }

    #[test]
    fn short_slices_sort_stably_by_insertion() {
        let mut pairs = vec![(2, 'a'), (1, 'b'), (2, 'c'), (1, 'd'), (0, 'e')];
        pairs.go_sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            pairs,
            vec![(0, 'e'), (1, 'b'), (1, 'd'), (2, 'a'), (2, 'c')]
        );
    }

    #[test]
    fn sorts_random_slices_of_every_pivot_strategy_size() {
        for length in [13, 49, 50, 51, 200, 1000, 5000] {
            assert_sorts_like_std(scrambled(length, u64::MAX));
        }
    }

    #[test]
    fn sorts_slices_with_many_duplicates() {
        assert_sorts_like_std(scrambled(2000, 3));
        assert_sorts_like_std(vec![5; 300]);
    }

    #[test]
    fn sorts_already_sorted_and_reversed_slices() {
        assert_sorts_like_std((0..500).collect());
        assert_sorts_like_std((0..500).rev().collect());
    }

    #[test]
    fn sorts_nearly_sorted_slices() {
        let mut data: Vec<u64> = (0..300).collect();
        data.swap(10, 11);
        data.swap(150, 290);
        assert_sorts_like_std(data);
    }

    #[test]
    fn sorts_pipe_organ_pattern_that_unbalances_partitions() {
        let data: Vec<u64> = (0..1024).chain((0..1024).rev()).collect();
        assert_sorts_like_std(data);
    }

    #[test]
    fn sorts_descending_with_reversed_comparator() {
        let mut data = scrambled(100, 1000);
        let mut expected = data.clone();
        expected.sort_unstable_by(|a, b| b.cmp(a));
        data.go_sort_by(|a, b| b.cmp(a));
        assert_eq!(data, expected);
    }

    #[test]
    fn orders_equal_elements_exactly_as_go_slices_sort_func() {
        // Expected order produced by Go 1.27 slices.SortFunc on the same input.
        let mut pairs: Vec<(u64, usize)> = scrambled(40, 4).into_iter().zip(0..).collect();
        pairs.go_sort_by(|a, b| a.0.cmp(&b.0));
        let indices: Vec<usize> = pairs.iter().map(|&(_, index)| index).collect();
        assert_eq!(
            indices,
            vec![
                16, 39, 33, 3, 4, 25, 20, 19, 37, 34, 10, 31, 12, 29, 28, 5, 24, 17, 0, 23, 13, 1,
                22, 7, 36, 35, 9, 2, 32, 15, 30, 11, 14, 27, 26, 18, 6, 8, 38, 21
            ]
        );
    }

    #[test]
    fn bit_length_matches_go_bits_len() {
        assert_eq!(Pdqsort::<u8, fn(&u8, &u8) -> Ordering>::bit_length(0), 0);
        assert_eq!(Pdqsort::<u8, fn(&u8, &u8) -> Ordering>::bit_length(1), 1);
        assert_eq!(Pdqsort::<u8, fn(&u8, &u8) -> Ordering>::bit_length(8), 4);
        assert_eq!(Pdqsort::<u8, fn(&u8, &u8) -> Ordering>::bit_length(255), 8);
    }
}
