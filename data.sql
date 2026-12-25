CREATE DATABASE IF NOT EXISTS alex
  CHARACTER SET utf8mb4
  COLLATE utf8mb4_unicode_ci;

USE alex;

CREATE TABLE IF NOT EXISTS users (
  id CHAR(36) PRIMARY KEY,
  email VARCHAR(255) UNIQUE NOT NULL,
  password_hash VARCHAR(255) NOT NULL,
  created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB;

CREATE TABLE IF NOT EXISTS apps (
  id CHAR(36) PRIMARY KEY,
  user_id CHAR(36) NOT NULL,
  name VARCHAR(100) NOT NULL,
  package VARCHAR(255) NOT NULL,
  url VARCHAR(500) NOT NULL,
  verified TINYINT(1) DEFAULT 0,
  verify_token VARCHAR(255),
  verify_file VARCHAR(255),
  icon_path VARCHAR(500),
  config_json JSON,
  github_token_enc TEXT NULL,
  created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
  FOREIGN KEY (user_id) REFERENCES users(id)
) ENGINE=InnoDB;

CREATE TABLE IF NOT EXISTS builds (
  id CHAR(36) PRIMARY KEY,
  app_id CHAR(36) NOT NULL,
  apk_path VARCHAR(500),
  aab_path VARCHAR(500),
  qr_path VARCHAR(500),
  status ENUM('pending', 'building', 'success', 'failed') DEFAULT 'pending',
  error TEXT,
  created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
  FOREIGN KEY (app_id) REFERENCES apps(id)
) ENGINE=InnoDB;

CREATE TABLE IF NOT EXISTS sessions (
  token CHAR(36) PRIMARY KEY,
  user_id CHAR(36) NOT NULL,
  expires_at TIMESTAMP NOT NULL,
  FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
) ENGINE=InnoDB;

CREATE TABLE IF NOT EXISTS app_images (
  app_id CHAR(36) NOT NULL,
  image_key VARCHAR(64) NOT NULL,
  compressed_data LONGBLOB NOT NULL,
  updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (app_id, image_key),
  FOREIGN KEY (app_id) REFERENCES apps(id) ON DELETE CASCADE
) ENGINE=InnoDB;
