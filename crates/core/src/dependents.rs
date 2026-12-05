use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The components reachable from a directly pending release, following edges
/// from the dependency to its consumers. A cycle without a seed stays idle.
pub fn pending_components(
    dependencies: &BTreeMap<String, BTreeSet<String>>,
    direct: &BTreeSet<String>,
) -> BTreeSet<String> {
    pending_releases(dependencies, &BTreeMap::new(), direct).components
}

pub struct PendingReleases {
    pub components: BTreeSet<String>,
    /// Members activated by a peer rather than a commit or dependency.
    pub linked_peers: BTreeSet<String>,
}

/// Follow dependency edges and activate each linked group as a unit. Record
/// how a release was reached so a peer is not reported as a dependency.
pub fn pending_releases(
    dependencies: &BTreeMap<String, BTreeSet<String>>,
    groups: &BTreeMap<String, Vec<String>>,
    direct: &BTreeSet<String>,
) -> PendingReleases {
    let mut consumers = BTreeMap::<_, Vec<_>>::new();
    for (consumer, inputs) in dependencies {
        for input in inputs {
            consumers.entry(input).or_default().push(consumer);
        }
    }
    let mut groups_by_member: BTreeMap<_, _> = groups
        .values()
        .flat_map(|group| group.iter().map(move |member| (member, group)))
        .collect();
    let mut components = direct.clone();
    let mut linked_peers = BTreeSet::new();
    let mut queue: VecDeque<_> = direct.iter().collect();
    while let Some(input) = queue.pop_front() {
        if let Some(group) = groups_by_member.remove(input) {
            for member in group {
                groups_by_member.remove(member);
                if components.insert(member.clone()) {
                    linked_peers.insert(member.clone());
                    queue.push_back(member);
                }
            }
        }
        for &consumer in consumers.get(input).into_iter().flatten() {
            if components.insert(consumer.clone()) {
                queue.push_back(consumer);
            }
        }
    }
    PendingReleases {
        components,
        linked_peers,
    }
}

/// Keep one shortest witness from each direct cause through each immediate
/// dependency. This retains independent causes and branches without enumerating
/// every walk in a cyclic or densely connected graph.
pub fn dependency_paths<'a>(
    selected: &'a str,
    dependencies: &'a BTreeMap<String, BTreeSet<String>>,
    direct: &BTreeSet<String>,
    pending: &BTreeSet<String>,
) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    let Some(inputs) = dependencies.get(selected) else {
        return paths;
    };
    for input in inputs.intersection(pending) {
        let mut next = BTreeMap::from([(selected, selected), (input.as_str(), selected)]);
        let mut queue = VecDeque::from([input.as_str()]);
        while let Some(node) = queue.pop_front() {
            if direct.contains(node) {
                let mut path = vec![node.to_owned()];
                let mut current = node;
                while current != selected {
                    current = next[current];
                    path.push(current.to_owned());
                }
                paths.push(path);
            }
            if let Some(upstream) = dependencies.get(node) {
                for dependency in upstream.intersection(pending) {
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        next.entry(dependency)
                    {
                        entry.insert(node);
                        queue.push_back(dependency);
                    }
                }
            }
        }
    }
    paths.sort();
    paths
}
