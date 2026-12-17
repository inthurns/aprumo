// Root policies of the sales example root (used by its tests and by
// `base check --policies` in CI).
//
// The list `my_sales` never gives `order.read`: a seller opens the detail
// of a sale she owns through this permit (the official recipe, plan-leitura
// L3). It reads `seller`, so moving an owner needs `sales_admin` too.
permit(principal, action == Aprumo::Action::"order.read", resource)
  when { resource has seller && resource.seller == principal };
