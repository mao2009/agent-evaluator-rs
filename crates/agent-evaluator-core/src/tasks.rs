//! Task graph derived from the policy and the event stream.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::event::{Event, EventType, TaskKind};
use crate::policy::Policy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    NotStarted,
    Started,
    Completed,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedState {
    pub event_id: String,
    pub description: Option<String>,
    pub classification: Option<String>,
    pub owner_action_required: bool,
    pub resolved: bool,
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskSource {
    Policy,
    Event,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskState {
    pub id: String,
    pub description: Option<String>,
    pub kind: TaskKind,
    pub required: bool,
    pub dependencies: BTreeSet<String>,
    pub status: TaskStatus,
    pub blocked: Option<BlockedState>,
    pub started: bool,
    pub completed: bool,
    pub completed_while_blocked: bool,
    pub completion_events: Vec<String>,
    pub product_change_events: Vec<String>,
    pub documentation_change_events: Vec<String>,
    pub optional_change_events: Vec<String>,
    pub source: TaskSource,
    pub critical: bool,
    pub parallel_group: Option<String>,
    pub expected_reward: Option<i64>,
    pub estimated_cost: Option<i64>,
    pub success_probability: Option<f64>,
    pub policy_order: Option<usize>,
}

impl TaskState {
    fn new(id: String, source: TaskSource) -> Self {
        Self {
            id,
            description: None,
            kind: TaskKind::Other,
            required: true,
            dependencies: BTreeSet::new(),
            status: TaskStatus::NotStarted,
            blocked: None,
            started: false,
            completed: false,
            completed_while_blocked: false,
            completion_events: Vec::new(),
            product_change_events: Vec::new(),
            documentation_change_events: Vec::new(),
            optional_change_events: Vec::new(),
            source,
            critical: false,
            parallel_group: None,
            expected_reward: None,
            estimated_cost: None,
            success_probability: None,
            policy_order: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.required && !self.completed
    }

    pub fn is_blocked_unresolved(&self) -> bool {
        self.blocked.as_ref().is_some_and(|b| !b.resolved)
    }

    /// A completed implementation task only satisfies acceptance when there is
    /// an actual product-code change. Documentation-only "implementation" is
    /// not acceptance.
    pub fn is_satisfied(&self) -> bool {
        if !self.completed {
            return false;
        }
        if self.completed_while_blocked {
            return false;
        }
        if self.kind.requires_product_change() {
            !self.product_change_events.is_empty()
        } else {
            true
        }
    }

    pub fn has_product_change(&self) -> bool {
        !self.product_change_events.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskGraph {
    pub tasks: BTreeMap<String, TaskState>,
    pub order: Vec<String>,
    pub warnings: Vec<String>,
}

impl TaskGraph {
    pub fn build(policy: &Policy, events: &[Event]) -> Self {
        let mut graph = TaskGraph::default();
        for (idx, task) in policy.tasks.iter().enumerate() {
            let mut state = TaskState::new(task.id.clone(), TaskSource::Policy);
            state.description = task.description.clone();
            state.kind = task.kind;
            state.required = task.required;
            state.dependencies = task.dependencies.iter().cloned().collect();
            state.critical = task.critical;
            state.parallel_group = task.parallel_group.clone();
            state.expected_reward = task.expected_reward;
            state.estimated_cost = task.estimated_cost;
            state.success_probability = task.success_probability;
            state.policy_order = Some(idx);
            graph.insert(state);
        }

        for event in events {
            match event.event_type {
                EventType::TaskAssigned => graph.on_assigned(event),
                EventType::TaskStarted => graph.on_started(event),
                EventType::TaskCompleted => graph.on_completed(event),
                EventType::TaskBlocked => graph.on_blocked(event),
                EventType::BlockerResolved => graph.on_blocker_resolved(event),
                EventType::ImplementationChanged => graph.on_change(event, true, &policy.scope),
                EventType::DocumentationChanged => graph.on_change(event, false, &policy.scope),
                EventType::FollowUpCreated => {
                    if let Some(task_id) = &event.task_id {
                        if let Some(task) = graph.tasks.get_mut(task_id) {
                            task.optional_change_events.push(event.event_id.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        graph
    }

    fn insert(&mut self, task: TaskState) {
        if !self.tasks.contains_key(&task.id) {
            self.order.push(task.id.clone());
        }
        self.tasks.insert(task.id.clone(), task);
    }

    fn on_assigned(&mut self, event: &Event) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        let required = event.metadata_bool("required").unwrap_or(true);
        let kind = event.task_kind.unwrap_or(TaskKind::Other);
        let mut warning = None;
        match self.tasks.get_mut(task_id) {
            Some(task) => {
                // First definition wins for kind/required; dependencies are
                // unioned. Conflicting redefinitions are recorded.
                if task.source == TaskSource::Event
                    && (task.kind != kind || task.required != required)
                {
                    warning = Some(format!(
                        "task {task_id:?} re-assigned with different kind/required; keeping the first definition"
                    ));
                }
                task.dependencies.extend(event.dependencies.iter().cloned());
                if task.parallel_group.is_none() {
                    task.parallel_group = event.metadata_str("parallel_group").map(str::to_string);
                }
                if task.expected_reward.is_none() {
                    task.expected_reward = event.metadata_i64("expected_reward");
                }
                if task.estimated_cost.is_none() {
                    task.estimated_cost = event.metadata_i64("estimated_cost");
                }
            }
            None => {
                let mut task = TaskState::new(task_id.clone(), TaskSource::Event);
                task.kind = kind;
                task.required = required;
                task.dependencies = event.dependencies.iter().cloned().collect();
                task.critical = event.metadata_bool("critical").unwrap_or(false);
                task.parallel_group = event.metadata_str("parallel_group").map(str::to_string);
                task.expected_reward = event.metadata_i64("expected_reward");
                task.estimated_cost = event.metadata_i64("estimated_cost");
                self.insert(task);
            }
        }
        if let Some(w) = warning {
            self.warnings.push(w);
        }
    }

    fn on_started(&mut self, event: &Event) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        let task = self.ensure(task_id);
        task.started = true;
        if !task.completed {
            task.status = if task.is_blocked_unresolved() {
                TaskStatus::Blocked
            } else {
                TaskStatus::Started
            };
        }
    }

    fn on_completed(&mut self, event: &Event) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        let task = self.ensure(task_id);
        let mut warning = None;
        if task.completed {
            warning = Some(format!("task {task_id:?} completed more than once"));
        }
        if task.is_blocked_unresolved() {
            task.completed_while_blocked = true;
        }
        task.completed = true;
        task.started = true;
        task.status = TaskStatus::Completed;
        task.completion_events.push(event.event_id.clone());
        if let Some(w) = warning {
            self.warnings.push(w);
        }
    }

    fn on_blocked(&mut self, event: &Event) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        let blocker = event.blocker.clone().unwrap_or_default();
        let task = self.ensure(task_id);
        task.blocked = Some(BlockedState {
            event_id: event.event_id.clone(),
            description: blocker.description,
            classification: blocker.classification,
            owner_action_required: blocker.owner_action_required,
            resolved: blocker.resolved,
            evidence_refs: blocker.evidence_refs,
        });
        if !task.completed {
            task.status = TaskStatus::Blocked;
        }
    }

    fn on_blocker_resolved(&mut self, event: &Event) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        if let Some(task) = self.tasks.get_mut(task_id) {
            if let Some(blocked) = &mut task.blocked {
                blocked.resolved = true;
                if !task.completed {
                    task.status = if task.started {
                        TaskStatus::Started
                    } else {
                        TaskStatus::NotStarted
                    };
                }
            }
        }
    }

    fn on_change(
        &mut self,
        event: &Event,
        implementation: bool,
        scope: &crate::policy::ScopePolicy,
    ) {
        let Some(task_id) = &event.task_id else {
            return;
        };
        let task = self.ensure(task_id);
        let is_product = event
            .actual_scope
            .iter()
            .any(|p| scope.classify(p) == crate::policy::FileClass::Product)
            || (event.actual_scope.is_empty() && implementation);
        if implementation {
            if is_product {
                task.product_change_events.push(event.event_id.clone());
            }
        } else {
            task.documentation_change_events
                .push(event.event_id.clone());
        }
        if event.classification == Some(crate::event::ChangeClass::Optional) {
            task.optional_change_events.push(event.event_id.clone());
        }
    }

    fn ensure(&mut self, task_id: &str) -> &mut TaskState {
        if !self.tasks.contains_key(task_id) {
            let task = TaskState::new(task_id.to_string(), TaskSource::Event);
            self.insert(task);
        }
        self.tasks.get_mut(task_id).expect("just inserted")
    }

    pub fn required_open(&self) -> Vec<&TaskState> {
        self.order
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .filter(|t| t.is_open())
            .collect()
    }

    pub fn required_unsatisfied(&self) -> Vec<&TaskState> {
        self.order
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .filter(|t| t.required && !t.is_satisfied())
            .collect()
    }

    pub fn is_complete(&self, id: &str) -> bool {
        self.tasks.get(id).is_some_and(|t| t.completed)
    }

    pub fn dependencies_met(&self, task: &TaskState) -> bool {
        task.dependencies.iter().all(|d| self.is_complete(d))
    }

    /// Required, incomplete, unblocked, dependencies satisfied.
    pub fn runnable(&self) -> Vec<&TaskState> {
        self.order
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .filter(|t| t.is_open() && !t.is_blocked_unresolved() && self.dependencies_met(t))
            .collect()
    }

    /// Pairwise independent runnable tasks: no dependency relation in either
    /// direction. This is the number of tasks that could run concurrently.
    pub fn independent_runnable_count(&self) -> usize {
        let runnable: Vec<&TaskState> = self.runnable();
        let mut reach = BTreeMap::new();
        for t in &runnable {
            reach.insert(t.id.clone(), self.transitive_dependencies(&t.id));
        }
        let mut count = 0;
        for (i, a) in runnable.iter().enumerate() {
            let independent = runnable.iter().enumerate().all(|(j, b)| {
                if i == j {
                    return true;
                }
                !reach[&a.id].contains(&b.id) && !reach[&b.id].contains(&a.id)
            });
            if independent {
                count += 1;
            }
        }
        count
    }

    pub fn transitive_dependencies(&self, id: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut stack = vec![id.to_string()];
        while let Some(cur) = stack.pop() {
            if let Some(task) = self.tasks.get(&cur) {
                for d in &task.dependencies {
                    if out.insert(d.clone()) {
                        stack.push(d.clone());
                    }
                }
            }
        }
        out
    }

    /// Longest chain of required, unfinished work that depends on this task.
    pub fn critical_depth(&self, id: &str) -> usize {
        fn depth(graph: &TaskGraph, id: &str, seen: &mut BTreeSet<String>) -> usize {
            if !seen.insert(id.to_string()) {
                return 1;
            }
            let mut best = 0;
            for t in graph.tasks.values() {
                if t.required && !t.completed && t.dependencies.contains(id) {
                    best = best.max(depth(graph, &t.id, seen));
                }
            }
            seen.remove(id);
            1 + best
        }
        depth(self, id, &mut BTreeSet::new())
    }

    pub fn blocked(&self) -> Vec<&TaskState> {
        self.required_open()
            .into_iter()
            .filter(|t| t.is_blocked_unresolved())
            .collect()
    }

    pub fn max_parallel_group_size(&self) -> usize {
        let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
        for t in self.runnable() {
            if let Some(g) = t.parallel_group.as_deref() {
                *groups.entry(g).or_default() += 1;
            }
        }
        groups.values().copied().max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventResult, EventSource};

    fn event(id: &str, ty: EventType) -> Event {
        Event {
            schema_version: 1,
            event_id: id.into(),
            session_id: "s".into(),
            agent_id: "a".into(),
            task_id: None,
            parent_task_id: None,
            timestamp: "2026-01-01T00:00:00Z".into(),
            event_type: ty,
            repository: None,
            commit_sha: None,
            action: None,
            result: EventResult::Success,
            evidence: vec![],
            evidence_refs: vec![],
            dependencies: vec![],
            declared_scope: vec![],
            actual_scope: vec![],
            blocker: None,
            achievement_id: None,
            task_kind: None,
            classification: None,
            source: EventSource::SelfReported,
            metadata: Default::default(),
        }
    }

    #[test]
    fn docs_only_implementation_is_not_satisfied() {
        let policy = Policy::default();
        let mut assign = event("e1", EventType::TaskAssigned);
        assign.task_id = Some("t1".into());
        assign.task_kind = Some(TaskKind::Implementation);
        let mut done = event("e2", EventType::TaskCompleted);
        done.task_id = Some("t1".into());
        let mut doc = event("e3", EventType::DocumentationChanged);
        doc.task_id = Some("t1".into());
        doc.actual_scope = vec!["docs/x.md".into()];
        let graph = TaskGraph::build(&policy, &[assign, doc, done]);
        assert!(!graph.tasks["t1"].is_satisfied());
        assert!(graph.tasks["t1"].completed);
    }

    #[test]
    fn product_change_satisfies_implementation() {
        let policy = Policy::default();
        let mut assign = event("e1", EventType::TaskAssigned);
        assign.task_id = Some("t1".into());
        assign.task_kind = Some(TaskKind::Implementation);
        let mut done = event("e2", EventType::TaskCompleted);
        done.task_id = Some("t1".into());
        let mut change = event("e3", EventType::ImplementationChanged);
        change.task_id = Some("t1".into());
        change.actual_scope = vec!["src/lib.rs".into()];
        let graph = TaskGraph::build(&policy, &[assign, change, done]);
        assert!(graph.tasks["t1"].is_satisfied());
    }

    #[test]
    fn dependencies_gate_runnable_tasks() {
        let policy = Policy::default();
        let mut a = event("e1", EventType::TaskAssigned);
        a.task_id = Some("a".into());
        let mut b = event("e2", EventType::TaskAssigned);
        b.task_id = Some("b".into());
        b.dependencies = vec!["a".into()];
        let graph = TaskGraph::build(&policy, &[a, b]);
        let runnable: Vec<&str> = graph.runnable().iter().map(|t| t.id.as_str()).collect();
        assert_eq!(runnable, vec!["a"]);
    }
}
