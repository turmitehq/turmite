-- The audit entry is also the receipt for a repeated request.
CREATE UNIQUE INDEX audit_log_admin_request ON audit_log ((data->>'request_id'))
    WHERE data->>'via' = 'admin';
