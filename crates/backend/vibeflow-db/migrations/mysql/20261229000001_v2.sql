-- VibeFlow 2.0: tools compiled from Rust, folders of workflows, task list of a ChatBot session.
ALTER TABLE `tool` ADD COLUMN `wasm` longtext;
ALTER TABLE `chat_flow` ADD COLUMN `folderId` longtext;
ALTER TABLE `chatbot_session` ADD COLUMN `tasks` longtext;

CREATE TABLE `workflow_folder` (
  `id` varchar(255) NOT NULL,
  `name` longtext NOT NULL,
  `parentId` longtext,
  `icon` longtext,
  `workspaceId` varchar(255) NOT NULL,
  `createdDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `updatedDate` datetime(3) NOT NULL DEFAULT CURRENT_TIMESTAMP(3),
  `rowid` bigint NOT NULL AUTO_INCREMENT UNIQUE,
  PRIMARY KEY (`id`)
) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ENGINE = InnoDB;
CREATE INDEX `IDX_workflow_folder_workspaceId` ON `workflow_folder` (`workspaceId`);
