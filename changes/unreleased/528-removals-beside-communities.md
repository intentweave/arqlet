- Removals, mixed write groups, `changeEdges` and memberships are taken in place in sessions with communities too, where the write
  touches no container that communities are made of: the labels of the communities are counted again, the rest of the view stays
  (#528, provisional). A write that touches a divided container takes the copying path as before.
