# -*- coding: utf-8 -*-
"""
Created on Sat Dec  5 20:33:01 2020


PES6 META SERVER


@author: Dell T7500_1
"""

import socket
import os
import time
from threading import Thread
import parser_part9 as parser
#from importlib import reload

class server_link(Thread):

    def __init__(self, host, port):
        super(server_link, self).__init__()
        self.game = None # game client socket not known yet
        self.port = port
        self.host = host
        self.server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.server.connect((host, port))

    # run in thread
    def run(self):
        while True: 
            data = self.server.recv(4096)
            if data: #if data received from pes6stars
                print ("[{}] <- {}".format(self.port, data[:100].encode('hex')))
                try:
                    #reload(parser)                        
                    parser.parse(data, self.port, 'server') ##tag data from the server
                except Exception as e:
                    print ('server[{}]'.format(self.port), e)
                # forward to client
                self.game.sendall(data) #forward this data from pes6stars to the pes6 client

class game_link(Thread):

    def __init__(self, host, port):
        super(game_link, self).__init__()
        self.server = None # real server socket not known yet
        self.port = port
        self.host = host
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind((host, port))
        sock.listen(1) #pes6 client connects to this
        # waiting for a connection
        self.game, addr = sock.accept()

    def run(self):
        while True: 
            data = self.game.recv(4096)
            if data: #if data received from pes6 client
                print ("[{}] -> {}".format(self.port, data[:100].encode('hex')))
                try:
                    #reload(parser)        
                    parser.parse(data, self.port, 'client') #tag data from the client
                except Exception as e:
                    print ('client[{}]'.format(self.port), e)
                # forward to server
                self.server.sendall(data)

class Proxy(Thread):

    def __init__(self, from_host, to_host, port):
        super(Proxy, self).__init__()
        self.from_host = from_host
        self.to_host = to_host
        self.port = port

    def run(self):
        while True:
            print ("[proxy({})] setting up".format(self.port))
            self.g2p = game_link(self.from_host, self.port) # waiting for a client
            self.p2s = server_link(self.to_host, self.port)
            print ("[proxy({})] connection established".format(self.port))
            self.g2p.server = self.p2s.server
            self.p2s.game = self.g2p.game

            self.g2p.start()
            self.p2s.start()


#pes6 server listens on these 8190, 8191, 10881, 20200, 20201, 20202, 20203

server_ip = '203.0.113.43'

master_server = Proxy('127.0.0.1', server_ip, 8190)
master_server.start()

game_servers = []

_game_server = Proxy('127.0.0.1', server_ip, 8191)
_game_server.start()
game_servers.append(_game_server)

_game_server = Proxy('127.0.0.1', server_ip, 10881) #news
_game_server.start()
game_servers.append(_game_server)

_game_server = Proxy('127.0.0.1', server_ip, 20200)
_game_server.start()
game_servers.append(_game_server)

_game_server = Proxy('127.0.0.1', server_ip, 20201)
_game_server.start()
game_servers.append(_game_server)

_game_server = Proxy('127.0.0.1', server_ip, 20202)
_game_server.start()
game_servers.append(_game_server)

_game_server = Proxy('127.0.0.1', server_ip, 20203)
_game_server.start()
game_servers.append(_game_server)

hosts_location=r"C:\Windows\System32\drivers\etc\hosts"
hosts_temp="hosts"
blocked_websites=['pes6gate-ec.winning-eleven.net']
redirect="127.0.0.1"


with open(hosts_location,"r+") as file:
    content=file.read()
    for website in blocked_websites:
        if website in content:
            file.seek(0,0) 
            file.write(redirect+"\t"+website+"\n")
        else:
            file.seek(0,2) 
            file.write(redirect+"\t"+website+"\n")

while True:
    time.sleep(5)
    try:
        cmd = input('$ ')
        if cmd[:4] == 'quit':
            os._exit(0)
    except Exception as e:
        print (e)

