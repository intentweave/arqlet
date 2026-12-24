- A deferred write on a session without communities (or with none made) takes `changeEdges` and memberships in place too, alone
  or with removals and additions, where the session is held by nothing else (#528, provisional). New ends beside removed nodes,
  and every write the copying path refuses, take the copying path as before; answers are the same.
