-- Tracking numbers stored with a scanner's AIM symbology identifier
-- ("]C1", "]d2", ...) in front, before normalize() dropped it.
UPDATE parcels
SET tracking = substr(tracking, 4)
WHERE tracking GLOB '][A-Za-z][A-Za-z0-9]*'
  AND NOT EXISTS (
    SELECT 1 FROM parcels AS other
    WHERE other.tracking = substr(parcels.tracking, 4)
      AND other.handed_out_at IS NULL
      AND parcels.handed_out_at IS NULL
  );
