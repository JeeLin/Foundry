-- Tasks created before project attribution existed belong to the only
-- non-archived project when that is unambiguous; otherwise they stay
-- unassigned and remain visible in the all-projects view.
UPDATE project_tasks
SET project = (
    SELECT name FROM projects WHERE archived = 0 ORDER BY rowid LIMIT 1
)
WHERE project = ''
  AND (SELECT COUNT(*) FROM projects WHERE archived = 0) = 1;
