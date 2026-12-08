// Root policies of the bank's example root (used by its tests and by
// `base check --policies` in CI).
forbid(principal, action == Aprumo::Action::"account.create", resource)
  unless { resource has holder && resource.holder == principal };
forbid(principal, action == Aprumo::Action::"transfer.approve", resource)
  unless { resource has approvers && principal in resource.approvers };
