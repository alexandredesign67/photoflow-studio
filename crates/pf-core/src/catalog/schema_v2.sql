-- PhotoFlow Studio: esquema 2 (Fase 5, exportação).
-- Só acrescenta colunas; nenhum dado existente é alterado.

-- Ordem da foto no trabalho ({seq} no nome do arquivo).
ALTER TABLE export_history ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
-- Versão de edição e configuração usadas: permitem pular o que já foi exportado igual.
ALTER TABLE export_history ADD COLUMN edit_version INTEGER;
ALTER TABLE export_history ADD COLUMN settings_hash TEXT;
CREATE INDEX export_history_photo_idx ON export_history(photo_id, status);

-- Nome do perfil no momento do trabalho (o perfil pode ser renomeado ou excluído depois).
ALTER TABLE export_jobs ADD COLUMN profile_name TEXT NOT NULL DEFAULT '';
