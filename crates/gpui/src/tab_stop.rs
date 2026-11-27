use std::{fmt::Debug, ops::Range};

use ::sum_tree::SumTree;
use collections::FxHashMap;
use sum_tree::Bias;

use crate::{FocusHandle, FocusId};

/// Represents a collection of focus handles using the tab-index APIs.
#[derive(Debug)]
pub(crate) struct TabStopMap {
    current_path: TabStopPath,
    pub(crate) insertion_history: Vec<TabStopOperation>,
    by_id: FxHashMap<FocusId, TabStopNode>,
    order: SumTree<TabStopNode>,
    /// The groups still open, each with where it began in
    /// `insertion_history` if it's a scope
    open_groups: Vec<Option<usize>>,
    /// Each closed scope's span of `insertion_history`: the nodes inserted
    /// within it
    scopes: Vec<Range<usize>>,
}

#[derive(Debug, Clone)]
pub enum TabStopOperation {
    Insert(FocusHandle),
    Group(TabIndex),
    /// A group traversal doesn't leave (see [`TabStopMap::begin_scope`])
    Scope(TabIndex),
    GroupEnd,
}

impl TabStopOperation {
    fn focus_handle(&self) -> Option<&FocusHandle> {
        match self {
            TabStopOperation::Insert(focus_handle) => Some(focus_handle),
            _ => None,
        }
    }
}

type TabIndex = isize;

#[derive(Debug, Default, PartialEq, Eq, Clone, Ord, PartialOrd)]
struct TabStopPath(smallvec::SmallVec<[TabIndex; 6]>);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct TabStopNode {
    /// Path to access the node in the tree
    /// The final node in the list is a leaf node corresponding to an actual focus handle,
    /// all other nodes are group nodes
    path: TabStopPath,
    /// index into the backing array of nodes. Corresponds to insertion order
    node_insertion_index: usize,

    /// Whether this node is a tab stop
    tab_stop: bool,
}

impl Ord for TabStopNode {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.path
            .cmp(&other.path)
            .then(self.node_insertion_index.cmp(&other.node_insertion_index))
    }
}

impl PartialOrd for TabStopNode {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(&other))
    }
}

impl Default for TabStopMap {
    fn default() -> Self {
        Self {
            current_path: TabStopPath::default(),
            insertion_history: Vec::new(),
            by_id: FxHashMap::default(),
            order: SumTree::new(()),
            open_groups: Vec::new(),
            scopes: Vec::new(),
        }
    }
}

impl TabStopMap {
    pub fn insert(&mut self, focus_handle: &FocusHandle) {
        self.insertion_history
            .push(TabStopOperation::Insert(focus_handle.clone()));
        let mut path = self.current_path.clone();
        path.0.push(focus_handle.tab_index);
        let order = TabStopNode {
            node_insertion_index: self.insertion_history.len() - 1,
            tab_stop: focus_handle.tab_stop,
            path,
        };
        self.by_id.insert(focus_handle.id, order.clone());
        self.order.insert_or_replace(order, ());
    }

    pub fn begin_group(&mut self, tab_index: isize) {
        self.insertion_history
            .push(TabStopOperation::Group(tab_index));
        self.current_path.0.push(tab_index);
        self.open_groups.push(None);
    }

    /// Begins a group that `next` and `prev` don't leave: from a node inside
    /// it (its container's own node included), they go round its tab stops
    /// only, wrapping at its ends. Within the innermost scope holding the
    /// focused node when scopes nest. Ended by [`Self::end_group`].
    pub fn begin_scope(&mut self, tab_index: isize) {
        self.insertion_history
            .push(TabStopOperation::Scope(tab_index));
        self.current_path.0.push(tab_index);
        self.open_groups.push(Some(self.insertion_history.len()));
    }

    pub fn end_group(&mut self) {
        self.insertion_history.push(TabStopOperation::GroupEnd);
        self.current_path.0.pop();
        if let Some(Some(start)) = self.open_groups.pop() {
            self.scopes.push(start..self.insertion_history.len());
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn next(&self, focused_id: Option<&FocusId>) -> Option<FocusHandle> {
        let node = focused_id.and_then(|id| self.tab_node_for_focus_id(id));
        let scope = node.and_then(|node| self.scope_of(node));
        node.and_then(|node| self.next_inner(node, scope.as_ref()))
            .or_else(|| self.first_in(scope.as_ref()))
            .and_then(|order| self.focus_handle_for_order(order))
    }

    fn next_inner(&self, node: &TabStopNode, scope: Option<&Range<usize>>) -> Option<&TabStopNode> {
        let mut cursor = self.order.cursor::<TabStopNode>(());
        cursor.seek(&node, Bias::Left);
        cursor.next();
        while let Some(item) = cursor.item()
            && !Self::reachable(item, scope)
        {
            cursor.next();
        }

        cursor.item()
    }

    fn first_in(&self, scope: Option<&Range<usize>>) -> Option<&TabStopNode> {
        let first = self.order.first()?;
        if Self::reachable(first, scope) {
            Some(first)
        } else {
            self.next_inner(first, scope)
        }
    }

    pub fn prev(&self, focused_id: Option<&FocusId>) -> Option<FocusHandle> {
        let node = focused_id.and_then(|id| self.tab_node_for_focus_id(id));
        let scope = node.and_then(|node| self.scope_of(node));
        node.and_then(|node| self.prev_inner(node, scope.as_ref()))
            .or_else(|| self.last_in(scope.as_ref()))
            .and_then(|order| self.focus_handle_for_order(order))
    }

    fn prev_inner(&self, node: &TabStopNode, scope: Option<&Range<usize>>) -> Option<&TabStopNode> {
        let mut cursor = self.order.cursor::<TabStopNode>(());
        cursor.seek(&node, Bias::Left);
        cursor.prev();
        while let Some(item) = cursor.item()
            && !Self::reachable(item, scope)
        {
            cursor.prev();
        }

        cursor.item()
    }

    fn last_in(&self, scope: Option<&Range<usize>>) -> Option<&TabStopNode> {
        let last = self.order.last()?;
        if Self::reachable(last, scope) {
            Some(last)
        } else {
            self.prev_inner(last, scope)
        }
    }

    /// A tab stop, and inside `scope` if there is one.
    fn reachable(node: &TabStopNode, scope: Option<&Range<usize>>) -> bool {
        node.tab_stop && scope.is_none_or(|scope| scope.contains(&node.node_insertion_index))
    }

    /// The innermost scope holding `node`. Scopes nest, so it's the one
    /// that began last.
    fn scope_of(&self, node: &TabStopNode) -> Option<Range<usize>> {
        self.scopes
            .iter()
            .filter(|scope| scope.contains(&node.node_insertion_index))
            .max_by_key(|scope| scope.start)
            .cloned()
    }

    pub fn replay(&mut self, nodes: &[TabStopOperation]) {
        for node in nodes {
            match node {
                TabStopOperation::Insert(focus_handle) => self.insert(focus_handle),
                TabStopOperation::Group(tab_index) => self.begin_group(*tab_index),
                TabStopOperation::Scope(tab_index) => self.begin_scope(*tab_index),
                TabStopOperation::GroupEnd => self.end_group(),
            }
        }
    }

    pub fn paint_index(&self) -> usize {
        self.insertion_history.len()
    }

    pub(crate) fn tab_stop_count(&self) -> usize {
        self.by_id.values().filter(|node| node.tab_stop).count()
    }

    fn focus_handle_for_order(&self, order: &TabStopNode) -> Option<FocusHandle> {
        let handle = self.insertion_history[order.node_insertion_index].focus_handle();
        debug_assert!(
            handle.is_some(),
            "The order node did not correspond to an element, this is a GPUI bug"
        );
        handle.cloned()
    }

    fn tab_node_for_focus_id(&self, focused_id: &FocusId) -> Option<&TabStopNode> {
        let Some(order) = self.by_id.get(focused_id) else {
            return None;
        };
        Some(order)
    }
}

mod sum_tree_impl {
    use sum_tree::SeekTarget;

    use crate::tab_stop::{TabStopNode, TabStopPath};

    #[derive(Clone, Debug)]
    pub struct TabStopOrderNodeSummary {
        max_index: usize,
        max_path: TabStopPath,
        pub tab_stops: usize,
    }

    pub type TabStopCount = usize;

    impl sum_tree::ContextLessSummary for TabStopOrderNodeSummary {
        fn zero() -> Self {
            TabStopOrderNodeSummary {
                max_index: 0,
                max_path: TabStopPath::default(),
                tab_stops: 0,
            }
        }

        fn add_summary(&mut self, summary: &Self) {
            self.max_index = summary.max_index;
            self.max_path = summary.max_path.clone();
            self.tab_stops += summary.tab_stops;
        }
    }

    impl sum_tree::KeyedItem for TabStopNode {
        type Key = Self;

        fn key(&self) -> Self::Key {
            self.clone()
        }
    }

    impl sum_tree::Item for TabStopNode {
        type Summary = TabStopOrderNodeSummary;

        fn summary(&self, _cx: <Self::Summary as sum_tree::Summary>::Context<'_>) -> Self::Summary {
            TabStopOrderNodeSummary {
                max_index: self.node_insertion_index,
                max_path: self.path.clone(),
                tab_stops: if self.tab_stop { 1 } else { 0 },
            }
        }
    }

    impl<'a> sum_tree::Dimension<'a, TabStopOrderNodeSummary> for TabStopCount {
        fn zero(_: <TabStopOrderNodeSummary as sum_tree::Summary>::Context<'_>) -> Self {
            0
        }

        fn add_summary(
            &mut self,
            summary: &'a TabStopOrderNodeSummary,
            _: <TabStopOrderNodeSummary as sum_tree::Summary>::Context<'_>,
        ) {
            *self += summary.tab_stops;
        }
    }

    impl<'a> sum_tree::Dimension<'a, TabStopOrderNodeSummary> for TabStopNode {
        fn zero(_: <TabStopOrderNodeSummary as sum_tree::Summary>::Context<'_>) -> Self {
            TabStopNode::default()
        }

        fn add_summary(
            &mut self,
            summary: &'a TabStopOrderNodeSummary,
            _: <TabStopOrderNodeSummary as sum_tree::Summary>::Context<'_>,
        ) {
            self.node_insertion_index = summary.max_index;
            self.path = summary.max_path.clone();
        }
    }

    impl<'a, 'b> SeekTarget<'a, TabStopOrderNodeSummary, TabStopNode> for &'b TabStopNode {
        fn cmp(
            &self,
            cursor_location: &TabStopNode,
            _: <TabStopOrderNodeSummary as sum_tree::Summary>::Context<'_>,
        ) -> std::cmp::Ordering {
            Iterator::cmp(self.path.0.iter(), cursor_location.path.0.iter()).then(
                <usize as Ord>::cmp(
                    &self.node_insertion_index,
                    &cursor_location.node_insertion_index,
                ),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use itertools::Itertools as _;

    use crate::{FocusHandle, FocusId, FocusMap, TabStopMap};
    use std::sync::Arc;

    #[test]
    fn test_tab_handles() {
        let focus_map = Arc::new(FocusMap::default());
        let mut tab_index_map = TabStopMap::default();

        let focus_handles = [
            FocusHandle::new(&focus_map).tab_stop(true).tab_index(0),
            FocusHandle::new(&focus_map).tab_stop(true).tab_index(1),
            FocusHandle::new(&focus_map).tab_stop(true).tab_index(1),
            FocusHandle::new(&focus_map),
            FocusHandle::new(&focus_map).tab_index(2),
            FocusHandle::new(&focus_map).tab_stop(true).tab_index(0),
            FocusHandle::new(&focus_map).tab_stop(true).tab_index(2),
        ];

        for handle in focus_handles.iter() {
            tab_index_map.insert(handle);
        }
        let expected = [
            focus_handles[0].clone(),
            focus_handles[5].clone(),
            focus_handles[1].clone(),
            focus_handles[2].clone(),
            focus_handles[6].clone(),
        ];

        let mut prev = None;
        let mut found = vec![];
        for _ in 0..expected.len() {
            let handle = tab_index_map.next(prev.as_ref()).unwrap();
            prev = Some(handle.id);
            found.push(handle.id);
        }

        assert_eq!(
            found,
            expected.iter().map(|handle| handle.id).collect::<Vec<_>>()
        );

        // Select first tab index if no handle is currently focused.
        assert_eq!(tab_index_map.next(None), Some(expected[0].clone()));
        // Select last tab index if no handle is currently focused.
        assert_eq!(tab_index_map.prev(None), expected.last().cloned(),);

        assert_eq!(
            tab_index_map.next(Some(&expected[0].id)),
            Some(expected[1].clone())
        );
        assert_eq!(
            tab_index_map.next(Some(&expected[1].id)),
            Some(expected[2].clone())
        );
        assert_eq!(
            tab_index_map.next(Some(&expected[2].id)),
            Some(expected[3].clone())
        );
        assert_eq!(
            tab_index_map.next(Some(&expected[3].id)),
            Some(expected[4].clone())
        );
        assert_eq!(
            tab_index_map.next(Some(&expected[4].id)),
            Some(expected[0].clone())
        );

        // prev
        assert_eq!(tab_index_map.prev(None), Some(expected[4].clone()));
        assert_eq!(
            tab_index_map.prev(Some(&expected[0].id)),
            Some(expected[4].clone())
        );
        assert_eq!(
            tab_index_map.prev(Some(&expected[1].id)),
            Some(expected[0].clone())
        );
        assert_eq!(
            tab_index_map.prev(Some(&expected[2].id)),
            Some(expected[1].clone())
        );
        assert_eq!(
            tab_index_map.prev(Some(&expected[3].id)),
            Some(expected[2].clone())
        );
        assert_eq!(
            tab_index_map.prev(Some(&expected[4].id)),
            Some(expected[3].clone())
        );
    }

    #[test]
    fn test_tab_non_stop_filtering() {
        let focus_map = Arc::new(FocusMap::default());
        let mut tab_index_map = TabStopMap::default();

        // Check that we can query next from a non-stop tab
        let tab_non_stop_1 = FocusHandle::new(&focus_map).tab_stop(false).tab_index(1);
        let tab_stop_2 = FocusHandle::new(&focus_map).tab_stop(true).tab_index(2);
        tab_index_map.insert(&tab_non_stop_1);
        tab_index_map.insert(&tab_stop_2);
        let result = tab_index_map.next(Some(&tab_non_stop_1.id)).unwrap();
        assert_eq!(result.id, tab_stop_2.id);

        // Check that we skip over non-stop tabs
        let tab_stop_0 = FocusHandle::new(&focus_map).tab_stop(true).tab_index(0);
        let tab_non_stop_0 = FocusHandle::new(&focus_map).tab_stop(false).tab_index(0);
        tab_index_map.insert(&tab_stop_0);
        tab_index_map.insert(&tab_non_stop_0);
        let result = tab_index_map.next(Some(&tab_stop_0.id)).unwrap();
        assert_eq!(result.id, tab_stop_2.id);
    }

    #[must_use]
    struct TabStopMapTest {
        tab_map: TabStopMap,
        focus_map: Arc<FocusMap>,
        expected: Vec<(usize, FocusId)>,
    }

    impl TabStopMapTest {
        #[must_use]
        fn new() -> Self {
            Self {
                tab_map: TabStopMap::default(),
                focus_map: Arc::new(FocusMap::default()),
                expected: Vec::default(),
            }
        }

        #[must_use]
        fn tab_non_stop(mut self, index: isize) -> Self {
            let handle = FocusHandle::new(&self.focus_map)
                .tab_stop(false)
                .tab_index(index);
            self.tab_map.insert(&handle);
            self
        }

        #[must_use]
        fn tab_stop(mut self, index: isize, expected: usize) -> Self {
            let handle = FocusHandle::new(&self.focus_map)
                .tab_stop(true)
                .tab_index(index);
            self.tab_map.insert(&handle);
            self.expected.push((expected, handle.id));
            self.expected.sort_by_key(|(expected, _)| *expected);
            self
        }

        #[must_use]
        fn tab_group(mut self, tab_index: isize, children: impl FnOnce(Self) -> Self) -> Self {
            self.tab_map.begin_group(tab_index);
            self = children(self);
            self.tab_map.end_group();
            self
        }

        fn traverse_tab_map(
            &self,
            traverse: impl Fn(&TabStopMap, Option<&FocusId>) -> Option<FocusHandle>,
        ) -> Vec<FocusId> {
            let mut last_focus_id = None;
            let mut found = vec![];
            for _ in 0..self.expected.len() {
                let handle = traverse(&self.tab_map, last_focus_id.as_ref()).unwrap();
                last_focus_id = Some(handle.id);
                found.push(handle.id);
            }
            found
        }

        fn assert(self) {
            let mut expected = self.expected.iter().map(|(_, id)| *id).collect_vec();

            // Check next order
            let forward_found = self.traverse_tab_map(|tab_map, prev| tab_map.next(prev));
            assert_eq!(forward_found, expected);

            // Test overflow. Last to first
            assert_eq!(
                self.tab_map
                    .next(forward_found.last())
                    .map(|handle| handle.id),
                expected.first().cloned()
            );

            // Check previous order
            let reversed_found = self.traverse_tab_map(|tab_map, prev| tab_map.prev(prev));
            expected.reverse();
            assert_eq!(reversed_found, expected);

            // Test overflow. First to last
            assert_eq!(
                self.tab_map
                    .prev(reversed_found.last())
                    .map(|handle| handle.id),
                expected.first().cloned(),
            );
        }
    }

    #[test]
    fn test_with_disabled_tab_stop() {
        TabStopMapTest::new()
            .tab_stop(0, 0)
            .tab_non_stop(1)
            .tab_stop(2, 1)
            .tab_stop(3, 2)
            .assert();
    }

    #[test]
    fn test_with_multiple_disabled_tab_stops() {
        TabStopMapTest::new()
            .tab_non_stop(0)
            .tab_stop(1, 0)
            .tab_non_stop(3)
            .tab_stop(3, 1)
            .tab_non_stop(4)
            .assert();
    }

    #[test]
    fn test_tab_group_functionality() {
        TabStopMapTest::new()
            .tab_stop(0, 0)
            .tab_stop(0, 1)
            .tab_group(2, |t| t.tab_stop(0, 2).tab_stop(1, 3))
            .tab_stop(3, 4)
            .tab_stop(4, 5)
            .assert()
    }

    #[test]
    fn test_sibling_groups() {
        TabStopMapTest::new()
            .tab_stop(0, 0)
            .tab_stop(1, 1)
            .tab_group(2, |test| test.tab_stop(0, 2).tab_stop(1, 3))
            .tab_stop(3, 4)
            .tab_stop(4, 5)
            .tab_group(6, |test| test.tab_stop(0, 6).tab_stop(1, 7))
            .tab_stop(7, 8)
            .tab_stop(8, 9)
            .assert();
    }

    #[test]
    fn test_nested_group() {
        TabStopMapTest::new()
            .tab_stop(0, 0)
            .tab_stop(1, 1)
            .tab_group(2, |t| {
                t.tab_group(0, |t| t.tab_stop(0, 2).tab_stop(1, 3))
                    .tab_stop(1, 4)
            })
            .tab_stop(3, 5)
            .tab_stop(4, 6)
            .assert();
    }

    #[test]
    fn test_sibling_nested_groups() {
        TabStopMapTest::new()
            .tab_stop(0, 0)
            .tab_stop(1, 1)
            .tab_group(2, |builder| {
                builder
                    .tab_stop(0, 2)
                    .tab_stop(2, 5)
                    .tab_group(1, |builder| builder.tab_stop(0, 3).tab_stop(1, 4))
                    .tab_group(3, |builder| builder.tab_stop(0, 6).tab_stop(1, 7))
            })
            .tab_stop(3, 8)
            .tab_stop(4, 9)
            .assert();
    }

    #[test]
    fn test_sibling_nested_groups_out_of_order() {
        TabStopMapTest::new()
            .tab_stop(9, 9)
            .tab_stop(8, 8)
            .tab_group(7, |builder| {
                builder
                    .tab_stop(0, 2)
                    .tab_stop(2, 5)
                    .tab_group(3, |builder| builder.tab_stop(1, 7).tab_stop(0, 6))
                    .tab_group(1, |builder| builder.tab_stop(0, 3).tab_stop(1, 4))
            })
            .tab_stop(3, 0)
            .tab_stop(4, 1)
            .assert();
    }

    /// `count` tab stops at index 0, inserted in order.
    fn stops(focus_map: &Arc<FocusMap>, map: &mut TabStopMap, count: usize) -> Vec<FocusHandle> {
        (0..count)
            .map(|_| {
                let handle = FocusHandle::new(focus_map).tab_stop(true).tab_index(0);
                map.insert(&handle);
                handle
            })
            .collect()
    }

    fn next_id(map: &TabStopMap, from: Option<&FocusHandle>) -> Option<FocusId> {
        map.next(from.map(|handle| &handle.id))
            .map(|handle| handle.id)
    }

    fn prev_id(map: &TabStopMap, from: Option<&FocusHandle>) -> Option<FocusId> {
        map.prev(from.map(|handle| &handle.id))
            .map(|handle| handle.id)
    }

    #[test]
    fn test_scope_wraps_inside_itself() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        let before = stops(&focus_map, &mut map, 1);
        map.begin_scope(0);
        let inside = stops(&focus_map, &mut map, 3);
        map.end_group();
        let after = stops(&focus_map, &mut map, 1);

        assert_eq!(next_id(&map, Some(&inside[0])), Some(inside[1].id));
        assert_eq!(next_id(&map, Some(&inside[1])), Some(inside[2].id));
        // Wraps round to its first, not on to what follows it
        assert_eq!(next_id(&map, Some(&inside[2])), Some(inside[0].id));
        assert_eq!(prev_id(&map, Some(&inside[0])), Some(inside[2].id));
        assert_eq!(prev_id(&map, Some(&inside[2])), Some(inside[1].id));

        // Outside it, traversal covers the whole map, the scope's stops included.
        // A group's stops come after its siblings at the group's own tab index
        // (`test_sibling_groups`), so `after` comes before them
        assert_eq!(next_id(&map, Some(&before[0])), Some(after[0].id));
        assert_eq!(next_id(&map, Some(&after[0])), Some(inside[0].id));
        assert_eq!(prev_id(&map, Some(&before[0])), Some(inside[2].id));
        assert_eq!(next_id(&map, None), Some(before[0].id));
    }

    #[test]
    fn test_scope_entered_from_its_container() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        let outside = stops(&focus_map, &mut map, 1);
        map.begin_scope(0);
        // The container's own handle, inserted inside its scope as a div does, not a stop
        let container = FocusHandle::new(&focus_map);
        map.insert(&container);
        let inside = stops(&focus_map, &mut map, 2);
        map.end_group();

        assert_eq!(next_id(&map, Some(&container)), Some(inside[0].id));
        assert_eq!(prev_id(&map, Some(&container)), Some(inside[1].id));
        assert_eq!(next_id(&map, Some(&inside[1])), Some(inside[0].id));
        assert_ne!(next_id(&map, Some(&inside[1])), Some(outside[0].id));
    }

    #[test]
    fn test_scope_skips_non_stops_and_keeps_a_lone_stop() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        map.begin_scope(0);
        let non_stop = FocusHandle::new(&focus_map).tab_index(0);
        map.insert(&non_stop);
        let only = stops(&focus_map, &mut map, 1);
        map.end_group();
        let outside = stops(&focus_map, &mut map, 1);

        assert_eq!(next_id(&map, Some(&only[0])), Some(only[0].id));
        assert_eq!(prev_id(&map, Some(&only[0])), Some(only[0].id));
        assert_eq!(next_id(&map, Some(&non_stop)), Some(only[0].id));
        assert_eq!(next_id(&map, Some(&outside[0])), Some(only[0].id));
    }

    #[test]
    fn test_scope_with_no_stops_finds_nothing() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        stops(&focus_map, &mut map, 1);
        map.begin_scope(0);
        let container = FocusHandle::new(&focus_map);
        map.insert(&container);
        map.end_group();

        assert_eq!(next_id(&map, Some(&container)), None);
        assert_eq!(prev_id(&map, Some(&container)), None);
    }

    #[test]
    fn test_nested_scopes_use_the_innermost() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        map.begin_scope(0);
        let outer = stops(&focus_map, &mut map, 2);
        map.begin_scope(0);
        let inner = stops(&focus_map, &mut map, 2);
        map.end_group();
        let outer_after = stops(&focus_map, &mut map, 1);
        map.end_group();

        assert_eq!(next_id(&map, Some(&inner[1])), Some(inner[0].id));
        assert_eq!(prev_id(&map, Some(&inner[0])), Some(inner[1].id));
        // The outer scope goes through the inner one's stops (after its own, as a
        // group's come after its siblings at the same index) and wraps at its ends
        assert_eq!(next_id(&map, Some(&outer[1])), Some(outer_after[0].id));
        assert_eq!(next_id(&map, Some(&outer_after[0])), Some(inner[0].id));
        assert_eq!(prev_id(&map, Some(&outer[0])), Some(inner[1].id));
    }

    #[test]
    fn test_sibling_scopes_with_equal_indices_stay_apart() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        map.begin_scope(0);
        let first = stops(&focus_map, &mut map, 2);
        map.end_group();
        // Same tab index, so the same path: told apart by where they were inserted
        map.begin_scope(0);
        let second = stops(&focus_map, &mut map, 2);
        map.end_group();

        assert_eq!(next_id(&map, Some(&first[1])), Some(first[0].id));
        assert_eq!(next_id(&map, Some(&second[1])), Some(second[0].id));
        assert_eq!(prev_id(&map, Some(&second[0])), Some(second[1].id));
    }

    #[test]
    fn test_scope_survives_replay() {
        let focus_map = Arc::new(FocusMap::default());
        let mut map = TabStopMap::default();
        let outside = stops(&focus_map, &mut map, 1);
        map.begin_scope(0);
        let inside = stops(&focus_map, &mut map, 2);
        map.end_group();

        // A cached view's operations replayed into the next frame's map, after other content
        let mut next_frame = TabStopMap::default();
        let other = stops(&focus_map, &mut next_frame, 1);
        next_frame.replay(&map.insertion_history);

        assert_eq!(next_id(&next_frame, Some(&inside[1])), Some(inside[0].id));
        assert_eq!(prev_id(&next_frame, Some(&inside[0])), Some(inside[1].id));
        assert_eq!(next_id(&next_frame, Some(&other[0])), Some(outside[0].id));
    }
}
